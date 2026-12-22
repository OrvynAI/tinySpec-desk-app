use crate::releases::{
    is_sha256, parse_hex, parse_sdk_json, sha256_matches, validate_app_package_header,
    validate_audited_layout, validate_runtime_image, validate_sdk_metadata,
    validate_usb_boot_contract, AppManifest, AppMetadata, ParsedSdkJson, ReleaseLayoutSummary,
    RuntimeMetadata, SdkJson, SdkProfile, SdkRelease, MAX_APP_BYTES, MAX_METADATA_BYTES,
    MAX_RUNTIME_BYTES,
};
use flate2::read::{DeflateDecoder, GzDecoder};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub const MAX_ARCHIVE_BYTES: usize = 128 * 1024 * 1024;
const MAX_BUNDLE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_BUNDLE_ENTRIES: usize = 16;
const MAX_TAR_STREAM_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SHA256SUMS_BYTES: usize = 512 * 1024;
const FOLDER_BUNDLE_MAGIC: &[u8; 8] = b"XSDKBUN1";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalPackageVariantInfo {
    pub layout: String,
    pub release: SdkRelease,
    pub runtime_bytes: Option<usize>,
    pub has_runtime_binary: bool,
    pub has_app_binary: bool,
    pub compatible_boot_profiles: Vec<u32>,
    pub legacy_identity_profiles: HashMap<String, u32>,
    pub ram_base: u32,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalSdkPackageInfo {
    pub file_name: String,
    pub archive_format: &'static str,
    pub package_kind: &'static str,
    pub detected_root: String,
    pub release: SdkRelease,
    pub runtime_bytes: Option<usize>,
    pub has_runtime_binary: bool,
    pub has_app_binary: bool,
    pub checksums_verified: bool,
    pub compatible_boot_profiles: Vec<u32>,
    pub legacy_identity_profiles: HashMap<String, u32>,
    pub ram_base: u32,
    pub variants: Vec<LocalPackageVariantInfo>,
}

#[derive(Clone)]
pub struct LoadedPackageVariant {
    pub info: LocalPackageVariantInfo,
    pub runtime_binary: Option<Vec<u8>>,
    pub app_binary: Option<Vec<u8>>,
}

#[derive(Clone)]
pub struct LoadedLocalPackage {
    pub info: LocalSdkPackageInfo,
    pub variants: Vec<LoadedPackageVariant>,
}

impl LoadedLocalPackage {
    pub fn primary_variant(&self) -> Option<&LoadedPackageVariant> {
        self.variants.first()
    }

    pub fn has_runtime_sha256(&self, sha: &str) -> bool {
        self.info.release.runtime_sha256 == sha
            || self
                .variants
                .iter()
                .any(|variant| variant.info.release.runtime_sha256 == sha)
    }

    pub fn has_package_sha256(&self, sha: &str) -> bool {
        self.info.release.package_sha256 == sha
            || self
                .variants
                .iter()
                .any(|variant| variant.info.release.package_sha256 == sha)
    }

    pub fn select_for_device(
        &self,
        info: &[u8],
        identity: &[u8],
    ) -> Result<&LoadedPackageVariant, String> {
        let mut matched = Vec::new();
        let mut last_error = None;
        for variant in &self.variants {
            let Some(profile) = variant.info.release.sdk_profile.as_ref() else {
                continue;
            };
            match validate_usb_boot_contract(info, identity, profile) {
                Ok(_) => matched.push(variant),
                Err(error) => last_error = Some(error),
            }
        }
        if matched.len() == 1 {
            return Ok(matched[0]);
        }
        if matched.len() > 1 {
            return Err(
                "Firmware package matched multiple layouts for this device; refusing to erase or write."
                    .into(),
            );
        }
        if self.variants.len() > 1 {
            return Err(
                "No exact matching Flash layout was found in this firmware bundle for the connected device; no erase allowed."
                    .into(),
            );
        }
        Err(last_error.unwrap_or_else(|| {
            "Device boot_profile_id or Flash layout is incompatible with this firmware package."
                .into()
        }))
    }
}

#[derive(Deserialize)]
struct FirmwareBundleManifest {
    format: String,
    version: u32,
    entries: Vec<FirmwareBundleEntry>,
}

#[derive(Deserialize)]
struct FirmwareBundleEntry {
    layout: String,
    profile: SdkProfile,
    ram_base: u32,
    runtime_version: String,
    app_manifest: AppManifest,
    runtime: FirmwareBundleBlob,
    app: FirmwareBundleAppBlob,
}

#[derive(Deserialize)]
struct FirmwareBundleBlob {
    file: String,
    sha256: String,
    size: usize,
}

#[derive(Deserialize)]
struct FirmwareBundleAppBlob {
    file: String,
    sha256: String,
    size: u32,
    runtime_sha256: String,
}

enum ExtractedArchive {
    Sdk(ExtractedSdkFiles),
    Bundle {
        manifest_bytes: Vec<u8>,
        blobs: HashMap<String, Vec<u8>>,
        all_paths: HashSet<String>,
    },
}

struct ExtractedSdkFiles {
    archive_format: &'static str,
    detected_root: String,
    sdk_json: Vec<u8>,
    sha256sums_json: Option<Vec<u8>>,
    relative_files: HashMap<String, Vec<u8>>,
}

const TARGET_FILES: [(&str, usize); 14] = [
    ("sdk.json", MAX_METADATA_BYTES),
    ("SHA256SUMS.json", MAX_SHA256SUMS_BYTES),
    ("firmware/runtime-build.json", MAX_METADATA_BYTES),
    ("firmware/app-package.json", MAX_METADATA_BYTES),
    ("firmware/tinyspec_runtime.bin", MAX_RUNTIME_BYTES),
    ("firmware/hello.xapp", MAX_APP_BYTES),
    ("firmware/legacy/runtime-build.json", MAX_METADATA_BYTES),
    ("firmware/legacy/app-package.json", MAX_METADATA_BYTES),
    ("firmware/legacy/tinyspec_runtime.bin", MAX_RUNTIME_BYTES),
    ("firmware/legacy/hello.xapp", MAX_APP_BYTES),
    ("firmware/ble-v2/runtime-build.json", MAX_METADATA_BYTES),
    ("firmware/ble-v2/app-package.json", MAX_METADATA_BYTES),
    ("firmware/ble-v2/tinyspec_runtime.bin", MAX_RUNTIME_BYTES),
    ("firmware/ble-v2/hello.xapp", MAX_APP_BYTES),
];

fn normalize_archive_path(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    let replaced = raw.replace('\\', "/");
    let trimmed = replaced.trim_start_matches('/');
    if trimmed.is_empty() || trimmed.ends_with('/') {
        return None;
    }
    let mut parts = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return None;
        }
        parts.push(segment);
    }
    if parts.is_empty() {
        return None;
    }
    if parts[0] == "__MACOSX" {
        return None;
    }
    if parts.last().is_some_and(|name| name.starts_with("._")) {
        return None;
    }
    Some(parts.join("/"))
}

fn target_limit_for_path(path: &str) -> Option<(&'static str, usize)> {
    for (suffix, limit) in TARGET_FILES {
        if path == suffix {
            return Some((suffix, limit));
        }
        if let Some(prefix) = path.strip_suffix(suffix) {
            if prefix.ends_with('/') {
                return Some((suffix, limit));
            }
        }
    }
    None
}

fn detect_sdk_root<'a, I>(paths: I) -> Result<String, String>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut roots: Vec<String> = Vec::new();
    for path in paths {
        let root = if path == "sdk.json" {
            Some(String::new())
        } else {
            path.strip_suffix("/sdk.json")
                .map(|prefix| format!("{prefix}/"))
        };
        if let Some(root) = root {
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
    }
    if roots.is_empty() {
        return Err(
            "No sdk.json was detected in this package. Please upload a full tinySpec SDK release archive (.zip / .tar.gz) or extracted SDK folder."
                .into(),
        );
    }
    roots.sort_by_key(|root| (root.matches('/').count(), root.len()));
    let min_depth = roots[0].matches('/').count();
    let shallowest: Vec<_> = roots
        .iter()
        .filter(|root| root.matches('/').count() == min_depth)
        .collect();
    if shallowest.len() > 1 {
        return Err(
            "Multiple sdk.json manifests were found at the same level. Please upload a single SDK release package."
                .into(),
        );
    }
    Ok(roots.remove(0))
}

fn assemble_extracted(
    archive_format: &'static str,
    mut files: HashMap<String, Vec<u8>>,
) -> Result<ExtractedSdkFiles, String> {
    let root = detect_sdk_root(files.keys().map(String::as_str))?;
    let mut take_file = |rel: &str| -> Option<Vec<u8>> {
        let key = format!("{root}{rel}");
        files.remove(&key)
    };
    let sdk_json = take_file("sdk.json").ok_or_else(|| "Missing sdk.json in SDK package".to_string())?;
    let sha256sums_json = take_file("SHA256SUMS.json");
    let mut relative_files = HashMap::new();
    for (rel, _) in TARGET_FILES {
        if rel == "sdk.json" || rel == "SHA256SUMS.json" {
            continue;
        }
        if let Some(data) = take_file(rel) {
            relative_files.insert(rel.to_string(), data);
        }
    }

    Ok(ExtractedSdkFiles {
        archive_format,
        detected_root: if root.is_empty() { "/".into() } else { root },
        sdk_json,
        sha256sums_json,
        relative_files,
    })
}

fn u16_le(data: &[u8], offset: usize) -> Result<u16, String> {
    data.get(offset..offset + 2)
        .and_then(|s| s.try_into().ok())
        .map(u16::from_le_bytes)
        .ok_or_else(|| "Truncated archive header".to_string())
}

fn u32_le(data: &[u8], offset: usize) -> Result<u32, String> {
    data.get(offset..offset + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| "Truncated archive header".to_string())
}

fn u64_le(data: &[u8], offset: usize) -> Result<u64, String> {
    data.get(offset..offset + 8)
        .and_then(|s| s.try_into().ok())
        .map(u64::from_le_bytes)
        .ok_or_else(|| "Truncated archive header".to_string())
}

fn extract_folder_bundle(bytes: &[u8]) -> Result<ExtractedSdkFiles, String> {
    let mut cursor = FOLDER_BUNDLE_MAGIC.len();
    let count = u32_le(bytes, cursor)? as usize;
    cursor += 4;
    if count == 0 || count > 64 {
        return Err("Invalid folder bundle entry count".into());
    }
    let mut files = HashMap::new();
    for _ in 0..count {
        let path_len = u32_le(bytes, cursor)? as usize;
        cursor += 4;
        if path_len == 0 || path_len > 1024 || cursor + path_len > bytes.len() {
            return Err("Invalid path entry in folder bundle".into());
        }
        let raw_path = std::str::from_utf8(&bytes[cursor..cursor + path_len])
            .map_err(|_| "Non-UTF-8 path in folder bundle".to_string())?;
        cursor += path_len;

        let data_len = u32_le(bytes, cursor)? as usize;
        cursor += 4;
        if cursor + data_len > bytes.len() {
            return Err("Truncated file payload in folder bundle".into());
        }
        let data = &bytes[cursor..cursor + data_len];
        cursor += data_len;

        if let Some(norm) = normalize_archive_path(raw_path) {
            if let Some((_, limit)) = target_limit_for_path(&norm) {
                if data.len() > limit {
                    return Err(format!("File {norm} exceeds the allowed size limit"));
                }
                files.insert(norm, data.to_vec());
            }
        }
    }
    assemble_extracted("folder", files)
}

struct ZipEntry {
    path: String,
    method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
}

fn find_zip_eocd(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 22 {
        return None;
    }
    let min_offset = bytes.len().saturating_sub(22 + 65535);
    let mut pos = bytes.len() - 22;
    loop {
        if bytes[pos..pos + 4] == [0x50, 0x4b, 0x05, 0x06] {
            let comment_len = u16::from_le_bytes([bytes[pos + 20], bytes[pos + 21]]) as usize;
            if pos + 22 + comment_len == bytes.len() {
                return Some(pos);
            }
        }
        if pos == min_offset {
            break;
        }
        pos -= 1;
    }
    None
}

fn parse_zip64_extra(
    extra: &[u8],
    uncompressed_size: &mut u64,
    compressed_size: &mut u64,
    local_header_offset: &mut u64,
) -> Result<(), String> {
    let mut pos = 0;
    while pos + 4 <= extra.len() {
        let id = u16_le(extra, pos)?;
        let size = u16_le(extra, pos + 2)? as usize;
        pos += 4;
        if pos + size > extra.len() {
            break;
        }
        if id == 0x0001 {
            let field = &extra[pos..pos + size];
            let mut offset = 0;
            if *uncompressed_size == u32::MAX as u64 {
                *uncompressed_size = u64_le(field, offset)?;
                offset += 8;
            }
            if *compressed_size == u32::MAX as u64 {
                *compressed_size = u64_le(field, offset)?;
                offset += 8;
            }
            if *local_header_offset == u32::MAX as u64 {
                *local_header_offset = u64_le(field, offset)?;
            }
            return Ok(());
        }
        pos += size;
    }
    Ok(())
}

fn decompress_zip_entry(bytes: &[u8], entry: &ZipEntry, limit: usize) -> Result<Vec<u8>, String> {
    if entry.uncompressed_size > limit as u64 {
        return Err(format!(
            "ZIP entry {} exceeds the allowed size limit",
            entry.path
        ));
    }
    let local_offset = usize::try_from(entry.local_header_offset)
        .map_err(|_| "ZIP local header offset overflow".to_string())?;
    if local_offset + 30 > bytes.len()
        || bytes[local_offset..local_offset + 4] != [0x50, 0x4b, 0x03, 0x04]
    {
        return Err(format!("Corrupted ZIP local header for {}", entry.path));
    }
    let local_name_len = u16_le(bytes, local_offset + 26)? as usize;
    let local_extra_len = u16_le(bytes, local_offset + 28)? as usize;
    let data_start = local_offset + 30 + local_name_len + local_extra_len;
    let comp_len = usize::try_from(entry.compressed_size)
        .map_err(|_| "ZIP compressed size overflow".to_string())?;
    let data_end = data_start
        .checked_add(comp_len)
        .filter(|&end| end <= bytes.len())
        .ok_or_else(|| format!("Truncated ZIP entry data for {}", entry.path))?;
    let compressed = &bytes[data_start..data_end];

    let decompressed = match entry.method {
        0 => {
            if compressed.len() as u64 != entry.uncompressed_size {
                return Err(format!("ZIP stored size mismatch for {}", entry.path));
            }
            compressed.to_vec()
        }
        8 => {
            let mut decoder = DeflateDecoder::new(compressed).take(limit as u64 + 1);
            let mut out = Vec::with_capacity(entry.uncompressed_size as usize);
            decoder
                .read_to_end(&mut out)
                .map_err(|error| format!("Failed to decompress {}: {error}", entry.path))?;
            if out.len() > limit {
                return Err(format!(
                    "Decompressed ZIP entry {} exceeds size limit",
                    entry.path
                ));
            }
            if out.len() as u64 != entry.uncompressed_size {
                return Err(format!("Decompressed size mismatch for {}", entry.path));
            }
            out
        }
        other => {
            return Err(format!(
                "Unsupported ZIP compression method {other} for {}",
                entry.path
            ));
        }
    };

    if crc32fast::hash(&decompressed) != entry.crc32 {
        return Err(format!("ZIP CRC-32 mismatch for {}", entry.path));
    }
    Ok(decompressed)
}

fn extract_zip(bytes: &[u8]) -> Result<ExtractedArchive, String> {
    let eocd_offset =
        find_zip_eocd(bytes).ok_or_else(|| "Invalid or truncated ZIP archive".to_string())?;
    let mut cd_entries = u64::from(u16_le(bytes, eocd_offset + 10)?);
    let mut cd_size = u64::from(u32_le(bytes, eocd_offset + 12)?);
    let mut cd_offset = u64::from(u32_le(bytes, eocd_offset + 16)?);

    // Handle ZIP64 End of Central Directory if present.
    if (cd_entries == u16::MAX as u64
        || cd_size == u32::MAX as u64
        || cd_offset == u32::MAX as u64)
        && eocd_offset >= 20
        && bytes[eocd_offset - 20..eocd_offset - 16] == [0x50, 0x4b, 0x06, 0x07]
    {
        let zip64_eocd_offset = u64_le(bytes, eocd_offset - 12)? as usize;
        if zip64_eocd_offset + 56 > bytes.len()
            || bytes[zip64_eocd_offset..zip64_eocd_offset + 4] != [0x50, 0x4b, 0x06, 0x06]
        {
            return Err("Invalid ZIP64 central directory header".into());
        }
        cd_entries = u64_le(bytes, zip64_eocd_offset + 32)?;
        cd_size = u64_le(bytes, zip64_eocd_offset + 40)?;
        cd_offset = u64_le(bytes, zip64_eocd_offset + 48)?;
    }

    let cd_start = usize::try_from(cd_offset).map_err(|_| "ZIP offset overflow".to_string())?;
    let cd_len = usize::try_from(cd_size).map_err(|_| "ZIP directory size overflow".to_string())?;
    let cd_end = cd_start
        .checked_add(cd_len)
        .filter(|&end| end <= bytes.len())
        .ok_or_else(|| "ZIP central directory exceeds file length".to_string())?;

    let mut entries = Vec::new();
    let mut cursor = cd_start;
    for _ in 0..cd_entries {
        if cursor + 46 > cd_end || bytes[cursor..cursor + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err("Corrupted ZIP central directory entry".into());
        }
        let method = u16_le(bytes, cursor + 10)?;
        let crc32 = u32_le(bytes, cursor + 16)?;
        let mut compressed_size = u64::from(u32_le(bytes, cursor + 20)?);
        let mut uncompressed_size = u64::from(u32_le(bytes, cursor + 24)?);
        let name_len = u16_le(bytes, cursor + 28)? as usize;
        let extra_len = u16_le(bytes, cursor + 30)? as usize;
        let comment_len = u16_le(bytes, cursor + 32)? as usize;
        let mut local_header_offset = u64::from(u32_le(bytes, cursor + 42)?);

        let name_start = cursor + 46;
        let extra_start = name_start + name_len;
        let next_cursor = extra_start + extra_len + comment_len;
        if next_cursor > cd_end {
            return Err("Truncated ZIP central directory metadata".into());
        }
        if uncompressed_size == u32::MAX as u64
            || compressed_size == u32::MAX as u64
            || local_header_offset == u32::MAX as u64
        {
            parse_zip64_extra(
                &bytes[extra_start..extra_start + extra_len],
                &mut uncompressed_size,
                &mut compressed_size,
                &mut local_header_offset,
            )?;
        }

        let raw_name = String::from_utf8_lossy(&bytes[name_start..extra_start]);
        if let Some(path) = normalize_archive_path(&raw_name) {
            entries.push(ZipEntry {
                path,
                method,
                crc32,
                compressed_size,
                uncompressed_size,
                local_header_offset,
            });
        }
        cursor = next_cursor;
    }

    let has_sdk_json = entries
        .iter()
        .any(|entry| entry.path == "sdk.json" || entry.path.ends_with("/sdk.json"));
    let has_bundle_manifest = entries.iter().any(|entry| entry.path == "manifest.json");
    if !has_sdk_json && has_bundle_manifest {
        if entries.len() > MAX_BUNDLE_ENTRIES {
            return Err("Oversized firmware bundle entry count".into());
        }
        let mut all_paths = HashSet::with_capacity(entries.len());
        let mut total_uncompressed: u64 = 0;
        for entry in &entries {
            if !all_paths.insert(entry.path.clone()) {
                return Err("Duplicate entries in firmware bundle".into());
            }
            total_uncompressed = total_uncompressed
                .checked_add(entry.uncompressed_size)
                .ok_or_else(|| "Firmware bundle size overflow".to_string())?;
            if total_uncompressed > MAX_BUNDLE_BYTES {
                return Err("Firmware bundle exceeds the 16 MiB size limit".into());
            }
        }
        let mut manifest_bytes = None;
        let mut blobs = HashMap::new();
        for entry in &entries {
            if entry.path == "manifest.json" {
                manifest_bytes = Some(decompress_zip_entry(bytes, entry, MAX_METADATA_BYTES)?);
            } else if entry.path.starts_with("blobs/") && entry.path.ends_with(".bin") {
                let data = decompress_zip_entry(bytes, entry, MAX_RUNTIME_BYTES)?;
                blobs.insert(entry.path.clone(), data);
            } else {
                return Err(format!("Unexpected entry in firmware bundle: {}", entry.path));
            }
        }
        let manifest_bytes =
            manifest_bytes.ok_or_else(|| "Missing manifest.json in firmware bundle".to_string())?;
        return Ok(ExtractedArchive::Bundle {
            manifest_bytes,
            blobs,
            all_paths,
        });
    }

    let root = detect_sdk_root(entries.iter().map(|entry| entry.path.as_str()))?;
    let mut files = HashMap::new();

    for entry in entries {
        let Some(rel) = entry.path.strip_prefix(&root) else {
            continue;
        };
        let Some((_, limit)) = TARGET_FILES.iter().find(|(name, _)| *name == rel).copied() else {
            continue;
        };
        let decompressed = decompress_zip_entry(bytes, &entry, limit)?;
        files.insert(entry.path, decompressed);
    }

    Ok(ExtractedArchive::Sdk(assemble_extracted("zip", files)?))
}

fn parse_tar_octal(field: &[u8]) -> Result<u64, String> {
    if field.first().is_some_and(|&byte| byte & 0x80 != 0) {
        // GNU base-256 positive integer encoding.
        let mut value = u64::from(field[0] & 0x7f);
        for &byte in &field[1..] {
            value = value
                .checked_shl(8)
                .ok_or_else(|| "TAR entry size overflow".to_string())?
                | u64::from(byte);
        }
        return Ok(value);
    }
    let trimmed = field
        .iter()
        .copied()
        .take_while(|&b| b != 0)
        .collect::<Vec<_>>();
    let text = std::str::from_utf8(&trimmed)
        .map_err(|_| "Invalid TAR header number".to_string())?
        .trim();
    if text.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(text, 8).map_err(|_| "Invalid TAR octal field".to_string())
}

fn tar_header_checksum_valid(header: &[u8; 512]) -> bool {
    let Ok(expected) = parse_tar_octal(&header[148..156]) else {
        return false;
    };
    let mut unsigned_sum: u64 = 0;
    let mut signed_sum: i64 = 0;
    for (idx, &byte) in header.iter().enumerate() {
        let effective = if (148..156).contains(&idx) { b' ' } else { byte };
        unsigned_sum += u64::from(effective);
        signed_sum += i64::from(effective as i8);
    }
    expected == unsigned_sum || (signed_sum >= 0 && expected == signed_sum as u64)
}

fn tar_cstr(field: &[u8]) -> String {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

fn parse_pax_path(payload: &[u8]) -> Option<String> {
    let mut pos = 0;
    while pos < payload.len() {
        let space = payload[pos..].iter().position(|&b| b == b' ')?;
        let len_text = std::str::from_utf8(&payload[pos..pos + space]).ok()?;
        let record_len: usize = len_text.parse().ok()?;
        if record_len == 0 || pos + record_len > payload.len() {
            break;
        }
        let body = &payload[pos + space + 1..pos + record_len];
        let body = body.strip_suffix(b"\n").unwrap_or(body);
        if let Some(path_bytes) = body.strip_prefix(b"path=") {
            return String::from_utf8(path_bytes.to_vec()).ok();
        }
        pos += record_len;
    }
    None
}

fn read_exact_or_eof<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<bool, String> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = reader
            .read(&mut buf[filled..])
            .map_err(|error| format!("Failed to read TAR archive: {error}"))?;
        if n == 0 {
            if filled == 0 {
                return Ok(false);
            }
            return Err("Truncated TAR archive".into());
        }
        filled += n;
    }
    Ok(true)
}

fn skip_exact<R: Read>(reader: &mut R, mut remaining: u64) -> Result<(), String> {
    let mut scratch = [0u8; 8192];
    while remaining > 0 {
        let to_read = (remaining as usize).min(scratch.len());
        let n = reader
            .read(&mut scratch[..to_read])
            .map_err(|error| format!("Failed to skip TAR entry: {error}"))?;
        if n == 0 {
            return Err("Truncated TAR entry payload".into());
        }
        remaining -= n as u64;
    }
    Ok(())
}

fn extract_tar_reader<R: Read>(
    reader: &mut R,
    archive_format: &'static str,
) -> Result<ExtractedSdkFiles, String> {
    let mut header = [0u8; 512];
    let mut next_long_name: Option<String> = None;
    let mut next_pax_path: Option<String> = None;
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut saw_header = false;

    loop {
        if !read_exact_or_eof(reader, &mut header)? {
            break;
        }
        if header.iter().all(|&b| b == 0) {
            break;
        }
        if !tar_header_checksum_valid(&header) {
            return Err("Invalid TAR header checksum".into());
        }
        saw_header = true;

        let size = parse_tar_octal(&header[124..136])?;
        let pad = (512 - (size % 512)) % 512;
        let typeflag = header[156];

        if typeflag == b'L' {
            if size > 64 * 1024 {
                return Err("TAR long filename exceeds limit".into());
            }
            let mut buf = vec![0u8; size as usize];
            if !read_exact_or_eof(reader, &mut buf)? {
                return Err("Truncated TAR long filename".into());
            }
            skip_exact(reader, pad)?;
            let name = tar_cstr(&buf);
            next_long_name = Some(name);
            continue;
        }
        if typeflag == b'x' {
            if size > 64 * 1024 {
                skip_exact(reader, size + pad)?;
            } else {
                let mut buf = vec![0u8; size as usize];
                if !read_exact_or_eof(reader, &mut buf)? {
                    return Err("Truncated PAX header".into());
                }
                skip_exact(reader, pad)?;
                next_pax_path = parse_pax_path(&buf);
            }
            continue;
        }
        if typeflag == b'g' {
            skip_exact(reader, size + pad)?;
            continue;
        }

        let name = if let Some(pax) = next_pax_path.take() {
            next_long_name = None;
            pax
        } else if let Some(long) = next_long_name.take() {
            long
        } else {
            let base = tar_cstr(&header[0..100]);
            let prefix = tar_cstr(&header[345..500]);
            if prefix.is_empty() {
                base
            } else {
                format!("{prefix}/{base}")
            }
        };

        let is_regular = typeflag == 0 || typeflag == b'0';
        let matched = if is_regular {
            normalize_archive_path(&name).and_then(|norm| {
                target_limit_for_path(&norm).map(|(_, limit)| (norm, limit))
            })
        } else {
            None
        };

        if let Some((norm, limit)) = matched {
            if size > limit as u64 {
                return Err(format!("TAR entry {norm} exceeds the allowed size limit"));
            }
            let mut data = vec![0u8; size as usize];
            if !data.is_empty() && !read_exact_or_eof(reader, &mut data)? {
                return Err(format!("Truncated TAR entry {norm}"));
            }
            skip_exact(reader, pad)?;
            files.insert(norm, data);
        } else {
            skip_exact(reader, size + pad)?;
        }
    }

    if !saw_header {
        return Err("Empty or invalid TAR archive".into());
    }
    assemble_extracted(archive_format, files)
}

fn extract_archive(bytes: &[u8]) -> Result<ExtractedArchive, String> {
    if bytes.is_empty() {
        return Err("Uploaded package is empty".into());
    }
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err("Uploaded package exceeds the 128 MiB limit".into());
    }
    if bytes.starts_with(FOLDER_BUNDLE_MAGIC) {
        return Ok(ExtractedArchive::Sdk(extract_folder_bundle(bytes)?));
    }
    if bytes.starts_with(&[0x50, 0x4b, 0x03, 0x04])
        || bytes.starts_with(&[0x50, 0x4b, 0x05, 0x06])
        || find_zip_eocd(bytes).is_some()
    {
        return extract_zip(bytes);
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut decoder = GzDecoder::new(bytes).take(MAX_TAR_STREAM_BYTES);
        return Ok(ExtractedArchive::Sdk(extract_tar_reader(&mut decoder, "tar.gz")?));
    }
    if bytes.len() >= 512 {
        let header: &[u8; 512] = bytes[..512].try_into().unwrap();
        if tar_header_checksum_valid(header) {
            let mut cursor = std::io::Cursor::new(bytes);
            return Ok(ExtractedArchive::Sdk(extract_tar_reader(&mut cursor, "tar")?));
        }
    }
    Err(
        "Unsupported file format. Please upload a .zip, .tar.gz, .tgz, .tar release archive, a unified firmware bundle (.zip), or select an extracted SDK folder."
            .into(),
    )
}

fn infer_release_tag(file_name: &str, detected_root: &str, runtime_ver: &str, app_ver: u32) -> String {
    let candidates = [
        detected_root.trim_matches('/'),
        file_name
            .strip_suffix(".tar.gz")
            .or_else(|| file_name.strip_suffix(".tgz"))
            .or_else(|| file_name.strip_suffix(".zip"))
            .or_else(|| file_name.strip_suffix(".tar"))
            .unwrap_or(file_name),
    ];

    for raw in candidates {
        for segment in raw.split(['/', '-', '_']) {
            let candidate = segment.trim();
            if let Some(rest) = candidate.strip_prefix('v').or_else(|| candidate.strip_prefix('V')) {
                if rest.contains('.')
                    && rest
                        .split('.')
                        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                {
                    return format!("v{rest}");
                }
            }
        }
        // GitHub archive folders often strip the leading 'v', e.g. "tinySpec-1.6"
        let lower = raw.to_ascii_lowercase();
        if let Some(idx) = lower.rfind("tinyspec-") {
            let tail = &raw[idx + "tinyspec-".len()..];
            let version = tail.strip_prefix('v').unwrap_or(tail);
            if version.contains('.')
                && version
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            {
                return format!("v{version}");
            }
        }
    }

    format!("local-{runtime_ver}-v{app_ver}")
}

fn verify_sdk_layout_variant(
    file_name: &str,
    detected_root: &str,
    firmware_dir: &str,
    sdk: SdkJson,
    relative_files: &mut HashMap<String, Vec<u8>>,
    sums: Option<&HashMap<String, String>>,
) -> Result<LoadedPackageVariant, String> {
    let rt_meta_rel = format!("{firmware_dir}/runtime-build.json");
    let app_meta_rel = format!("{firmware_dir}/app-package.json");
    let rt_bin_rel = format!("{firmware_dir}/tinyspec_runtime.bin");
    let app_bin_rel = format!("{firmware_dir}/hello.xapp");

    let runtime_build_json = relative_files
        .remove(&rt_meta_rel)
        .ok_or_else(|| format!("Missing {rt_meta_rel} in SDK package"))?;
    let app_package_json = relative_files
        .remove(&app_meta_rel)
        .ok_or_else(|| format!("Missing {app_meta_rel} in SDK package"))?;
    let runtime_bin = relative_files.remove(&rt_bin_rel);
    let app_bin = relative_files.remove(&app_bin_rel);

    if runtime_bin.is_none() && app_bin.is_none() {
        return Err(format!(
            "SDK manifests were found, but neither {rt_bin_rel} nor {app_bin_rel} is present."
        ));
    }

    let runtime: RuntimeMetadata = serde_json::from_slice(&runtime_build_json)
        .map_err(|_| format!("Invalid {rt_meta_rel} metadata"))?;
    let app: AppMetadata = serde_json::from_slice(&app_package_json)
        .map_err(|_| format!("Invalid {app_meta_rel} metadata"))?;

    validate_sdk_metadata(&runtime, &app, &sdk)
        .map_err(|_| "SDK manifests failed cross-file target, profile, or SHA-256 validation".to_string())?;

    if let Some(sums) = sums {
        let check_entry = |rel: &str, data: &[u8]| -> Result<(), String> {
            let expected = sums
                .get(rel)
                .ok_or_else(|| format!("SHA256SUMS.json is missing entry for {rel}"))?;
            if !sha256_matches(data, expected) {
                return Err(format!("SHA256SUMS.json checksum mismatch for {rel}"));
            }
            Ok(())
        };
        check_entry(&rt_meta_rel, &runtime_build_json)?;
        check_entry(&app_meta_rel, &app_package_json)?;
        if let Some(ref bin) = runtime_bin {
            check_entry(&rt_bin_rel, bin)?;
        }
        if let Some(ref bin) = app_bin {
            check_entry(&app_bin_rel, bin)?;
        }
    }

    let app_id = parse_hex(&app.manifest.app_id)
        .ok_or_else(|| format!("Invalid app_id in {app_meta_rel}"))?;
    let layout = sdk.profile.resolved_layout().to_string();
    let api_version = sdk.profile.api_version;
    let boot_profile_id = sdk.profile.boot_profile_id;
    let compatible_boot_profiles = sdk.profile.compatible_boot_profiles.clone();
    let legacy_identity_profiles = sdk.profile.legacy_identity_profiles.clone();
    let runtime_region_size = sdk.profile.runtime_region_size;
    let ram_base = app.ram_base;

    let tag = infer_release_tag(
        file_name,
        detected_root,
        &runtime.runtime_version,
        app.manifest.app_version,
    );

    let release = SdkRelease {
        tag,
        name: Some(file_name.to_string()),
        published_at: None,
        release_url: String::new(),
        runtime_version: runtime.runtime_version,
        runtime_sha256: runtime.sha256,
        app_version: app.manifest.app_version,
        min_runtime_api: app.manifest.min_runtime_api,
        api_version,
        boot_profile_id,
        profile: app.profile,
        package_bytes: app.size,
        package_sha256: app.sha256,
        layouts: vec![ReleaseLayoutSummary {
            layout: layout.clone(),
            boot_profile_id,
            package_bytes: app.size,
        }],
        app_id,
        ram_base,
        sdk_profile: Some(sdk.profile),
        firmware_dir: Some(firmware_dir.to_string()),
        remote_variants: Vec::new(),
    };

    if let Some(ref bin) = runtime_bin {
        if !sha256_matches(bin, &release.runtime_sha256) {
            return Err(format!("Runtime binary SHA-256 does not match {rt_meta_rel}"));
        }
        validate_runtime_image(bin, runtime_region_size)?;
    }

    if let Some(ref bin) = app_bin {
        validate_app_package_header(bin, &release, None)?;
    }

    let runtime_bytes = runtime_bin.as_ref().map(Vec::len);
    let variant_info = LocalPackageVariantInfo {
        layout,
        release,
        runtime_bytes,
        has_runtime_binary: runtime_bin.is_some(),
        has_app_binary: app_bin.is_some(),
        compatible_boot_profiles,
        legacy_identity_profiles,
        ram_base,
    };

    Ok(LoadedPackageVariant {
        info: variant_info,
        runtime_binary: runtime_bin,
        app_binary: app_bin,
    })
}

fn verify_extracted_sdk_files(
    file_name: String,
    mut extracted: ExtractedSdkFiles,
) -> Result<LoadedLocalPackage, String> {
    let parsed_sdk = parse_sdk_json(&extracted.sdk_json)
        .map_err(|_| "Invalid or unsupported sdk.json metadata".to_string())?;

    let sums: Option<HashMap<String, String>> = match extracted.sha256sums_json.as_deref() {
        Some(sums_bytes) => {
            let parsed: HashMap<String, String> = serde_json::from_slice(sums_bytes)
                .map_err(|_| "Invalid SHA256SUMS.json in SDK package".to_string())?;
            let expected = parsed
                .get("sdk.json")
                .ok_or_else(|| "SHA256SUMS.json is missing entry for sdk.json".to_string())?;
            if !sha256_matches(&extracted.sdk_json, expected) {
                return Err("SHA256SUMS.json checksum mismatch for sdk.json".into());
            }
            Some(parsed)
        }
        None => None,
    };
    let checksums_verified = sums.is_some();

    let mut variants = match parsed_sdk {
        ParsedSdkJson::V1(sdk) => {
            let variant = verify_sdk_layout_variant(
                &file_name,
                &extracted.detected_root,
                "firmware",
                sdk,
                &mut extracted.relative_files,
                sums.as_ref(),
            )?;
            vec![variant]
        }
        ParsedSdkJson::V2(mut layouts) => {
            let legacy_sdk = layouts
                .remove("legacy")
                .ok_or_else(|| "Missing legacy layout in sdk.json".to_string())?;
            let ble_v2_sdk = layouts
                .remove("ble-v2")
                .ok_or_else(|| "Missing ble-v2 layout in sdk.json".to_string())?;
            let legacy_var = verify_sdk_layout_variant(
                &file_name,
                &extracted.detected_root,
                "firmware/legacy",
                legacy_sdk,
                &mut extracted.relative_files,
                sums.as_ref(),
            )?;
            let ble_v2_var = verify_sdk_layout_variant(
                &file_name,
                &extracted.detected_root,
                "firmware/ble-v2",
                ble_v2_sdk,
                &mut extracted.relative_files,
                sums.as_ref(),
            )?;
            if legacy_var.info.release.runtime_version != ble_v2_var.info.release.runtime_version
                || legacy_var.info.release.app_version != ble_v2_var.info.release.app_version
                || legacy_var.info.release.api_version != ble_v2_var.info.release.api_version
            {
                return Err(
                    "SDK dual layouts must share the same Runtime, API, and App release versions"
                        .into(),
                );
            }
            vec![legacy_var, ble_v2_var]
        }
    };

    let summaries: Vec<ReleaseLayoutSummary> = variants
        .iter()
        .map(|v| ReleaseLayoutSummary {
            layout: v.info.layout.clone(),
            boot_profile_id: v.info.release.boot_profile_id,
            package_bytes: v.info.release.package_bytes,
        })
        .collect();
    for v in &mut variants {
        v.info.release.layouts = summaries.clone();
    }

    let primary = variants[0].info.clone();
    let has_runtime_binary = variants.iter().any(|v| v.info.has_runtime_binary);
    let has_app_binary = variants.iter().any(|v| v.info.has_app_binary);
    let variant_infos: Vec<LocalPackageVariantInfo> =
        variants.iter().map(|v| v.info.clone()).collect();
    let info = LocalSdkPackageInfo {
        file_name,
        archive_format: extracted.archive_format,
        package_kind: "sdk",
        detected_root: extracted.detected_root,
        release: primary.release,
        runtime_bytes: primary.runtime_bytes,
        has_runtime_binary,
        has_app_binary,
        checksums_verified,
        compatible_boot_profiles: primary.compatible_boot_profiles,
        legacy_identity_profiles: primary.legacy_identity_profiles,
        ram_base: primary.ram_base,
        variants: variant_infos,
    };

    Ok(LoadedLocalPackage { info, variants })
}

fn verify_extracted_firmware_bundle(
    file_name: String,
    manifest_bytes: &[u8],
    blobs: HashMap<String, Vec<u8>>,
    all_paths: HashSet<String>,
) -> Result<LoadedLocalPackage, String> {
    let manifest: FirmwareBundleManifest = serde_json::from_slice(manifest_bytes)
        .map_err(|_| "Invalid manifest.json in firmware bundle".to_string())?;
    if manifest.format != "tinyspec-firmware-bundle" || manifest.version != 1 {
        return Err("Unsupported firmware bundle format or version".into());
    }
    let layouts: HashSet<&str> = manifest.entries.iter().map(|e| e.layout.as_str()).collect();
    if manifest.entries.len() != 2 || !layouts.contains("legacy") || !layouts.contains("ble-v2") {
        return Err("Firmware bundle must contain both legacy and ble-v2 audited layouts".into());
    }

    let mut expected_paths = HashSet::new();
    expected_paths.insert("manifest.json".to_string());

    let mut runtime_versions = HashSet::new();
    let mut variants = Vec::with_capacity(manifest.entries.len());

    for entry in manifest.entries {
        validate_audited_layout(&entry.profile, &entry.layout)?;
        if entry.profile.resolved_layout() != entry.layout {
            return Err("Bundle entry layout does not match its profile metadata".into());
        }
        if !is_sha256(&entry.runtime.sha256) || !is_sha256(&entry.app.sha256) {
            return Err("Invalid SHA-256 digest in firmware bundle manifest".into());
        }
        let expected_runtime_path = format!("blobs/{}.bin", entry.runtime.sha256);
        let expected_app_path = format!("blobs/{}.bin", entry.app.sha256);
        if entry.runtime.file != expected_runtime_path || entry.app.file != expected_app_path {
            return Err("Unsafe or non-canonical payload path in firmware bundle".into());
        }
        expected_paths.insert(entry.runtime.file.clone());
        expected_paths.insert(entry.app.file.clone());

        let runtime_bin = blobs
            .get(&entry.runtime.file)
            .ok_or_else(|| format!("Missing Runtime payload {}", entry.runtime.file))?
            .clone();
        if runtime_bin.len() != entry.runtime.size
            || !sha256_matches(&runtime_bin, &entry.runtime.sha256)
        {
            return Err("Bundle Runtime payload checksum or length mismatch".into());
        }
        validate_runtime_image(&runtime_bin, entry.profile.runtime_region_size)?;

        let app_bin = blobs
            .get(&entry.app.file)
            .ok_or_else(|| format!("Missing App payload {}", entry.app.file))?
            .clone();
        if app_bin.len() != entry.app.size as usize
            || !sha256_matches(&app_bin, &entry.app.sha256)
        {
            return Err("Bundle App payload checksum or length mismatch".into());
        }
        if entry.app.runtime_sha256 != entry.runtime.sha256 {
            return Err("Bundle App/Runtime pairing SHA-256 mismatch".into());
        }

        let app_id = parse_hex(&entry.app_manifest.app_id)
            .ok_or_else(|| "Invalid app_id in firmware bundle".to_string())?;
        if parse_hex(&entry.app_manifest.min_runtime_api).is_none() {
            return Err("Invalid min_runtime_api in firmware bundle".into());
        }

        runtime_versions.insert(entry.runtime_version.clone());
        let tag = infer_release_tag(
            &file_name,
            "/",
            &entry.runtime_version,
            entry.app_manifest.app_version,
        );
        let compatible_boot_profiles = entry.profile.compatible_boot_profiles.clone();
        let legacy_identity_profiles = entry.profile.legacy_identity_profiles.clone();
        let release = SdkRelease {
            tag,
            name: Some(file_name.clone()),
            published_at: None,
            release_url: String::new(),
            runtime_version: entry.runtime_version,
            runtime_sha256: entry.runtime.sha256,
            app_version: entry.app_manifest.app_version,
            min_runtime_api: entry.app_manifest.min_runtime_api,
            api_version: entry.profile.api_version,
            boot_profile_id: entry.profile.boot_profile_id,
            profile: entry.profile.profile_id,
            package_bytes: entry.app.size,
            package_sha256: entry.app.sha256,
            layouts: Vec::new(),
            app_id,
            ram_base: entry.ram_base,
            sdk_profile: Some(entry.profile),
            firmware_dir: None,
            remote_variants: Vec::new(),
        };
        validate_app_package_header(&app_bin, &release, None)?;

        let runtime_bytes = Some(runtime_bin.len());
        let variant_info = LocalPackageVariantInfo {
            layout: entry.layout,
            release,
            runtime_bytes,
            has_runtime_binary: true,
            has_app_binary: true,
            compatible_boot_profiles,
            legacy_identity_profiles,
            ram_base: entry.ram_base,
        };
        variants.push(LoadedPackageVariant {
            info: variant_info,
            runtime_binary: Some(runtime_bin),
            app_binary: Some(app_bin),
        });
    }

    if all_paths != expected_paths {
        return Err("Unexpected extra or missing files in firmware bundle".into());
    }
    if runtime_versions.len() != 1 {
        return Err("All layouts in a firmware bundle must share the same Runtime version".into());
    }

    // Keep deterministic ordering: legacy first, ble-v2 second.
    variants.sort_by_key(|v| if v.info.layout == "legacy" { 0 } else { 1 });

    let primary = variants[0].info.clone();
    let variant_infos: Vec<LocalPackageVariantInfo> =
        variants.iter().map(|v| v.info.clone()).collect();
    let info = LocalSdkPackageInfo {
        file_name,
        archive_format: "zip",
        package_kind: "bundle",
        detected_root: "/".into(),
        release: primary.release,
        runtime_bytes: primary.runtime_bytes,
        has_runtime_binary: true,
        has_app_binary: true,
        checksums_verified: true,
        compatible_boot_profiles: primary.compatible_boot_profiles,
        legacy_identity_profiles: primary.legacy_identity_profiles,
        ram_base: primary.ram_base,
        variants: variant_infos,
    };

    Ok(LoadedLocalPackage { info, variants })
}

pub fn parse_and_verify_local_package(
    file_name: String,
    bytes: &[u8],
) -> Result<LoadedLocalPackage, String> {
    match extract_archive(bytes)? {
        ExtractedArchive::Sdk(extracted) => verify_extracted_sdk_files(file_name, extracted),
        ExtractedArchive::Bundle {
            manifest_bytes,
            blobs,
            all_paths,
        } => verify_extracted_firmware_bundle(file_name, &manifest_bytes, blobs, all_paths),
    }
}

fn collect_sdk_files_from_dir(
    dir: &Path,
    rel_prefix: &str,
    depth: usize,
    out: &mut HashMap<String, Vec<u8>>,
) -> Result<(), String> {
    if depth > 4 {
        return Ok(());
    }
    let entries = fs::read_dir(dir)
        .map_err(|error| format!("Failed to read directory {}: {error}", dir.display()))?;
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if matches!(
            name.as_str(),
            ".git" | "node_modules" | "target" | "__MACOSX"
        ) || name.starts_with("._")
        {
            continue;
        }
        let child_rel = if rel_prefix.is_empty() {
            name.clone()
        } else {
            format!("{rel_prefix}/{name}")
        };
        let path = entry.path();
        if file_type.is_dir() {
            collect_sdk_files_from_dir(&path, &child_rel, depth + 1, out)?;
        } else if file_type.is_file() {
            if let Some(norm) = normalize_archive_path(&child_rel) {
                if let Some((_, limit)) = target_limit_for_path(&norm) {
                    let meta = entry
                        .metadata()
                        .map_err(|error| format!("Failed to stat {}: {error}", path.display()))?;
                    if meta.len() > limit as u64 {
                        return Err(format!("File {norm} exceeds the allowed size limit"));
                    }
                    let data = fs::read(&path)
                        .map_err(|error| format!("Failed to read {}: {error}", path.display()))?;
                    out.insert(norm, data);
                }
            }
        }
    }
    Ok(())
}

pub fn parse_and_verify_local_paths(paths: Vec<String>) -> Result<LoadedLocalPackage, String> {
    if paths.is_empty() {
        return Err("No file or folder was dropped".into());
    }
    if paths.len() == 1 {
        let path = PathBuf::from(&paths[0]);
        let meta = fs::metadata(&path)
            .map_err(|error| format!("Could not access {}: {error}", path.display()))?;
        let display_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "sdk-release-package".into());
        if meta.is_file() {
            if meta.len() > MAX_ARCHIVE_BYTES as u64 {
                return Err("Dropped package exceeds the 128 MiB limit".into());
            }
            let bytes = fs::read(&path)
                .map_err(|error| format!("Failed to read {}: {error}", path.display()))?;
            return parse_and_verify_local_package(display_name, &bytes);
        }
        if meta.is_dir() {
            let mut files = HashMap::new();
            collect_sdk_files_from_dir(&path, &display_name, 0, &mut files)?;
            let extracted = assemble_extracted("folder", files)?;
            return verify_extracted_sdk_files(display_name, extracted);
        }
        return Err("Dropped item must be an archive file or an extracted SDK folder".into());
    }

    // Multiple dropped items (e.g. user selected all files inside an extracted SDK folder).
    let mut files = HashMap::new();
    let mut display_name = String::from("sdk-folder");
    for raw in &paths {
        let path = PathBuf::from(raw);
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let Some(name) = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
        else {
            continue;
        };
        if let Some(parent_name) = path
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
        {
            display_name = parent_name;
        }
        if meta.is_dir() {
            collect_sdk_files_from_dir(&path, &name, 1, &mut files)?;
        } else if meta.is_file() {
            if let Some(norm) = normalize_archive_path(&name) {
                if let Some((_, limit)) = target_limit_for_path(&norm) {
                    if meta.len() > limit as u64 {
                        return Err(format!("File {norm} exceeds the allowed size limit"));
                    }
                    let data = fs::read(&path)
                        .map_err(|error| format!("Failed to read {}: {error}", path.display()))?;
                    files.insert(norm, data);
                }
            }
        }
    }
    let extracted = assemble_extracted("folder", files)?;
    verify_extracted_sdk_files(display_name, extracted)
}

pub fn percent_decode_header(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Ok(hi), Ok(lo)) = (
                std::str::from_utf8(&bytes[i + 1..i + 2])
                    .and_then(|s| Ok(u8::from_str_radix(s, 16))),
                std::str::from_utf8(&bytes[i + 2..i + 3])
                    .and_then(|s| Ok(u8::from_str_radix(s, 16))),
            ) {
                if let (Ok(hi), Ok(lo)) = (hi, lo) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::DeflateEncoder, write::GzEncoder, Compression};
    use sha2::{Digest, Sha256};
    use std::io::Write;

    fn sha256_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn build_valid_esp32c3_image(payload: &[u8]) -> Vec<u8> {
        let mut image = vec![0u8; 24];
        image[0] = 0xe9;
        image[1] = 1;
        image[12..14].copy_from_slice(&5u16.to_le_bytes());
        image[23] = 1;
        image.extend_from_slice(&0x3fc8_0000u32.to_le_bytes());
        image.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        image.extend_from_slice(payload);
        let mut checksum = 0xefu8;
        for &byte in payload {
            checksum ^= byte;
        }
        let end = (image.len() + 16) & !15usize;
        image.resize(end, 0);
        image[end - 1] = checksum;
        let digest = Sha256::digest(&image);
        image.extend_from_slice(&digest);
        image
    }

    fn build_valid_xapp(
        min_api: u32,
        caps: u32,
        ram_base: u32,
        app_id: u32,
        app_version: u32,
    ) -> Vec<u8> {
        let mut pkg = vec![0u8; 128];
        pkg[..8].copy_from_slice(&[b'X', b'A', b'N', b'3', 3, 0, 76, 0]);
        pkg[8..12].copy_from_slice(&2u32.to_le_bytes());
        pkg[12..16].copy_from_slice(&min_api.to_le_bytes());
        pkg[16..20].copy_from_slice(&caps.to_le_bytes());
        let len = pkg.len() as u32;
        pkg[20..24].copy_from_slice(&len.to_le_bytes());
        pkg[56..60].copy_from_slice(&ram_base.to_le_bytes());
        pkg[68..72].copy_from_slice(&app_id.to_le_bytes());
        pkg[72..76].copy_from_slice(&app_version.to_le_bytes());
        pkg
    }

    fn sample_sdk_entries(prefix: &str) -> Vec<(String, Vec<u8>)> {
        let ram_base = 1_070_224_112u32;
        let profile_id = 1_414_742_893u32;
        let boot_profile_id = 1_414_742_887u32;
        let api_version = 0x0001_0036u32;
        let app_version = 150u32;

        let runtime_bin = build_valid_esp32c3_image(b"tinySpec-r56-runtime-image");
        let runtime_sha = sha256_hex(&runtime_bin);

        let app_bin = build_valid_xapp(0x0001_0036, 0x3, ram_base, 0x1001, app_version);
        let app_sha = sha256_hex(&app_bin);

        let sdk_json = format!(
            r#"{{
                "format_version": 1,
                "profile": {{
                    "profile_id": {profile_id},
                    "boot_profile_id": {boot_profile_id},
                    "compatible_boot_profiles": [1414742876],
                    "legacy_identity_profiles": {{"1414742850": 1414742876}},
                    "iap_partition_size": 196608,
                    "runtime_address": 393216,
                    "runtime_partition_size": 3801088,
                    "runtime_region_size": 1572864,
                    "app_region_offset": 1572864,
                    "app_region_size": 2228224,
                    "api_version": {api_version}
                }},
                "ram_base": {ram_base},
                "runtime_sha256": "{runtime_sha}"
            }}"#
        )
        .into_bytes();

        let runtime_json = format!(
            r#"{{
                "target": "esp32c3",
                "board": "tinyspec-c3",
                "profile": {profile_id},
                "runtime_version": "r56",
                "sha256": "{runtime_sha}"
            }}"#
        )
        .into_bytes();

        let app_json = format!(
            r#"{{
                "target": "esp32c3",
                "board": "tinyspec-c3",
                "profile": {profile_id},
                "size": {},
                "ram_base": {ram_base},
                "sha256": "{app_sha}",
                "runtime_sha256": "{runtime_sha}",
                "manifest": {{
                    "app_id": "0x1001",
                    "app_version": {app_version},
                    "min_runtime_api": "0x00010036"
                }}
            }}"#,
            app_bin.len()
        )
        .into_bytes();

        let sums_json = format!(
            r#"{{
                "sdk.json": "{}",
                "firmware/runtime-build.json": "{}",
                "firmware/app-package.json": "{}",
                "firmware/tinyspec_runtime.bin": "{runtime_sha}",
                "firmware/hello.xapp": "{app_sha}"
            }}"#,
            sha256_hex(&sdk_json),
            sha256_hex(&runtime_json),
            sha256_hex(&app_json)
        )
        .into_bytes();

        vec![
            (format!("{prefix}sdk.json"), sdk_json),
            (format!("{prefix}SHA256SUMS.json"), sums_json),
            (format!("{prefix}firmware/runtime-build.json"), runtime_json),
            (format!("{prefix}firmware/app-package.json"), app_json),
            (format!("{prefix}firmware/tinyspec_runtime.bin"), runtime_bin),
            (format!("{prefix}firmware/hello.xapp"), app_bin),
        ]
    }

    fn build_zip(entries: &[(String, Vec<u8>, bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data, deflate) in entries {
            let local_offset = out.len() as u32;
            let crc = crc32fast::hash(data);
            let (method, compressed) = if *deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(data).unwrap();
                (8u16, enc.finish().unwrap())
            } else {
                (0u16, data.clone())
            };
            let name_bytes = name.as_bytes();
            // Local file header
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&compressed);

            // Central directory entry
            central.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        // EOCD
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn append_tar_entry(out: &mut Vec<u8>, name: &str, typeflag: u8, data: &[u8]) {
        let mut header = [0u8; 512];
        let name_bytes = name.as_bytes();
        header[..name_bytes.len()].copy_from_slice(name_bytes);
        header[100..107].copy_from_slice(b"0000644");
        let size_oct = format!("{:011o}\0", data.len());
        header[124..136].copy_from_slice(size_oct.as_bytes());
        header[136..147].copy_from_slice(b"00000000000");
        header[148..156].fill(b' ');
        header[156] = typeflag;
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let sum: u32 = header.iter().map(|&b| u32::from(b)).sum();
        let sum_oct = format!("{sum:06o}\0 ");
        header[148..156].copy_from_slice(sum_oct.as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        let pad = (512 - (data.len() % 512)) % 512;
        out.resize(out.len() + pad, 0);
    }

    fn build_tar(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        // Simulate GitHub / git archive PAX global header
        let pax_global = b"52 comment=deadbeefdeadbeefdeadbeefdeadbeefdeadbeef\n";
        append_tar_entry(&mut out, "pax_global_header", b'g', pax_global);
        for (name, data) in entries {
            append_tar_entry(&mut out, name, b'0', data);
        }
        out.resize(out.len() + 1024, 0);
        out
    }

    fn build_folder_bundle(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(FOLDER_BUNDLE_MAGIC);
        out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (path, data) in entries {
            out.extend_from_slice(&(path.len() as u32).to_le_bytes());
            out.extend_from_slice(path.as_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
        }
        out
    }

    #[test]
    fn parses_and_verifies_zip_archive_with_nested_root_and_macos_noise() {
        let mut zip_entries: Vec<(String, Vec<u8>, bool)> = sample_sdk_entries("tinySpec-1.6/")
            .into_iter()
            .enumerate()
            .map(|(idx, (name, data))| (name, data, idx % 2 == 0))
            .collect();
        zip_entries.push(("__MACOSX/tinySpec-1.6/._sdk.json".into(), b"noise".to_vec(), false));
        zip_entries.push(("tinySpec-1.6/README.md".into(), b"# tinySpec".to_vec(), true));

        let archive = build_zip(&zip_entries);
        let loaded = parse_and_verify_local_package("tinySpec-v1.6.zip".into(), &archive).unwrap();

        assert_eq!(loaded.info.archive_format, "zip");
        assert_eq!(loaded.info.detected_root, "tinySpec-1.6/");
        assert_eq!(loaded.info.release.tag, "v1.6");
        assert_eq!(loaded.info.release.runtime_version, "r56");
        assert_eq!(loaded.info.release.app_version, 150);
        assert!(loaded.info.has_runtime_binary);
        assert!(loaded.info.has_app_binary);
        assert!(loaded.info.checksums_verified);
        assert_eq!(loaded.info.package_kind, "sdk");
        assert_eq!(loaded.variants.len(), 1);
        assert!(loaded.primary_variant().unwrap().runtime_binary.is_some());
        assert!(loaded.primary_variant().unwrap().app_binary.is_some());
    }

    #[test]
    fn parses_and_verifies_tar_gz_and_plain_tar_archives() {
        let entries = sample_sdk_entries("tinySpec-v1.7/");
        let tar = build_tar(&entries);

        let plain = parse_and_verify_local_package("tinySpec-v1.7.tar".into(), &tar).unwrap();
        assert_eq!(plain.info.archive_format, "tar");
        assert_eq!(plain.info.release.tag, "v1.7");
        assert!(plain.info.checksums_verified);

        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&tar).unwrap();
        let tgz_bytes = gz.finish().unwrap();

        let tgz = parse_and_verify_local_package("tinySpec-v1.7.tar.gz".into(), &tgz_bytes).unwrap();
        assert_eq!(tgz.info.archive_format, "tar.gz");
        assert_eq!(tgz.info.release.tag, "v1.7");
        assert!(tgz.info.has_runtime_binary);
        assert!(tgz.info.has_app_binary);
        assert!(tgz.info.checksums_verified);
    }

    #[test]
    fn parses_and_verifies_folder_bundle() {
        let entries = sample_sdk_entries("tinySpec-main/");
        let bundle = build_folder_bundle(&entries);

        let loaded = parse_and_verify_local_package("tinySpec-main".into(), &bundle).unwrap();
        assert_eq!(loaded.info.archive_format, "folder");
        assert_eq!(loaded.info.detected_root, "tinySpec-main/");
        assert_eq!(loaded.info.release.tag, "local-r56-v150");
        assert!(loaded.info.checksums_verified);
    }

    #[test]
    fn rejects_tampered_binary_or_missing_manifest() {
        let mut entries = sample_sdk_entries("tinySpec-v1.6/");
        // Flip one byte in runtime binary
        let runtime_entry = entries
            .iter_mut()
            .find(|(name, _)| name.ends_with("tinyspec_runtime.bin"))
            .unwrap();
        runtime_entry.1[32] ^= 0xff;
        let bundle = build_folder_bundle(&entries);
        let err = parse_and_verify_local_package("tampered".into(), &bundle)
            .err()
            .unwrap();
        assert!(err.contains("checksum mismatch") || err.contains("SHA-256"));

        // Archive without sdk.json
        let empty_zip = build_zip(&[("README.md".into(), b"hello".to_vec(), false)]);
        let err = parse_and_verify_local_package("other.zip".into(), &empty_zip)
            .err()
            .unwrap();
        assert!(err.contains("sdk.json"));

        // Non-archive payload
        let err = parse_and_verify_local_package("random.bin".into(), b"not an archive")
            .err()
            .unwrap();
        assert!(err.contains("Unsupported file format"));
    }

    #[test]
    fn decodes_percent_encoded_utf8_filename_header() {
        let encoded = "tinySpec-%E5%AE%8C%E6%95%B4%E5%8F%91%E5%B8%83%E5%8C%85-v1.6.zip";
        assert_eq!(
            percent_decode_header(encoded),
            "tinySpec-完整发布包-v1.6.zip"
        );
    }

    #[test]
    fn parses_dropped_file_and_directory_paths_from_disk() {
        let base = std::env::temp_dir().join(format!(
            "tinyspec-sdk-drop-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let dir_pkg = base.join("tinySpec-v1.8");
        fs::create_dir_all(dir_pkg.join("firmware")).unwrap();

        let entries = sample_sdk_entries("");
        for (rel, data) in &entries {
            let full = dir_pkg.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(full, data).unwrap();
        }

        // Dropped extracted folder
        let from_dir = parse_and_verify_local_paths(vec![dir_pkg.to_string_lossy().into_owned()])
            .unwrap();
        assert_eq!(from_dir.info.archive_format, "folder");
        assert_eq!(from_dir.info.release.tag, "v1.8");
        assert!(from_dir.info.checksums_verified);

        // Dropped .zip file on disk
        let zip_path = base.join("tinySpec-v1.9.zip");
        let zip_entries: Vec<(String, Vec<u8>, bool)> = sample_sdk_entries("tinySpec-1.9/")
            .into_iter()
            .map(|(name, data)| (name, data, true))
            .collect();
        fs::write(&zip_path, build_zip(&zip_entries)).unwrap();

        let from_zip = parse_and_verify_local_paths(vec![zip_path.to_string_lossy().into_owned()])
            .unwrap();
        assert_eq!(from_zip.info.archive_format, "zip");
        assert_eq!(from_zip.info.release.tag, "v1.9");
        assert!(from_zip.info.has_runtime_binary);
        assert!(from_zip.info.has_app_binary);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parses_dual_layout_firmware_bundle_and_selects_matching_device_layout() {
        let legacy_rt = build_valid_esp32c3_image(b"legacy-runtime-r89");
        let ble_v2_rt = build_valid_esp32c3_image(b"ble-v2-runtime-r89");
        let legacy_ram = 0x3fca_5af0u32;
        let ble_v2_ram = 0x3fca_5570u32;
        let legacy_app = build_valid_xapp(0x0001_0036, 0x3, legacy_ram, 0x1001, 162);
        let ble_v2_app = build_valid_xapp(0x0001_0036, 0x3, ble_v2_ram, 0x1001, 162);

        let legacy_rt_sha = sha256_hex(&legacy_rt);
        let ble_v2_rt_sha = sha256_hex(&ble_v2_rt);
        let legacy_app_sha = sha256_hex(&legacy_app);
        let ble_v2_app_sha = sha256_hex(&ble_v2_app);

        let manifest = serde_json::json!({
            "format": "tinyspec-firmware-bundle",
            "version": 1,
            "entries": [
                {
                    "layout": "legacy",
                    "profile": {
                        "layout": "legacy",
                        "profile_id": 1414742915u32,
                        "boot_profile_id": 1414742890u32,
                        "compatible_boot_profiles": [1414742876u32],
                        "legacy_identity_profiles": {},
                        "iap_partition_size": 0x30000u32,
                        "runtime_address": 0x60000u32,
                        "runtime_partition_size": 0x3a0000u32,
                        "runtime_region_size": 0x180000u32,
                        "app_region_offset": 0x180000u32,
                        "app_region_size": 0x220000u32,
                        "api_version": 65592u32
                    },
                    "ram_base": legacy_ram,
                    "runtime_version": "r89",
                    "app_manifest": {
                        "app_id": "0x1001",
                        "app_version": 162,
                        "min_runtime_api": "0x00010036"
                    },
                    "runtime": {
                        "file": format!("blobs/{legacy_rt_sha}.bin"),
                        "sha256": legacy_rt_sha,
                        "size": legacy_rt.len()
                    },
                    "app": {
                        "file": format!("blobs/{legacy_app_sha}.bin"),
                        "sha256": legacy_app_sha,
                        "size": legacy_app.len(),
                        "runtime_sha256": legacy_rt_sha
                    }
                },
                {
                    "layout": "ble-v2",
                    "profile": {
                        "layout": "ble-v2",
                        "profile_id": 1414742917u32,
                        "boot_profile_id": 1414742917u32,
                        "compatible_boot_profiles": [],
                        "legacy_identity_profiles": {},
                        "iap_partition_size": 0x70000u32,
                        "runtime_address": 0x90000u32,
                        "runtime_partition_size": 0x370000u32,
                        "runtime_region_size": 0x200000u32,
                        "app_region_offset": 0x200000u32,
                        "app_region_size": 0x170000u32,
                        "api_version": 65592u32
                    },
                    "ram_base": ble_v2_ram,
                    "runtime_version": "r89",
                    "app_manifest": {
                        "app_id": "0x1001",
                        "app_version": 162,
                        "min_runtime_api": "0x00010036"
                    },
                    "runtime": {
                        "file": format!("blobs/{ble_v2_rt_sha}.bin"),
                        "sha256": ble_v2_rt_sha,
                        "size": ble_v2_rt.len()
                    },
                    "app": {
                        "file": format!("blobs/{ble_v2_app_sha}.bin"),
                        "sha256": ble_v2_app_sha,
                        "size": ble_v2_app.len(),
                        "runtime_sha256": ble_v2_rt_sha
                    }
                }
            ]
        });

        let entries = vec![
            ("manifest.json".to_string(), serde_json::to_vec(&manifest).unwrap(), true),
            (format!("blobs/{legacy_rt_sha}.bin"), legacy_rt.clone(), true),
            (format!("blobs/{ble_v2_rt_sha}.bin"), ble_v2_rt.clone(), true),
            (format!("blobs/{legacy_app_sha}.bin"), legacy_app.clone(), true),
            (format!("blobs/{ble_v2_app_sha}.bin"), ble_v2_app.clone(), true),
        ];
        let zip_bytes = build_zip(&entries);
        let loaded = parse_and_verify_local_package("tinyspec-firmware.zip".into(), &zip_bytes).unwrap();
        assert_eq!(loaded.info.package_kind, "bundle");
        assert_eq!(loaded.variants.len(), 2);
        assert_eq!(loaded.variants[0].info.layout, "legacy");
        assert_eq!(loaded.variants[1].info.layout, "ble-v2");

        // Select ble-v2 device in IAP mode
        let mut info_v2 = [0u8; 60];
        info_v2[0] = 1;
        info_v2[1] = 1;
        for (off, val) in [(4, 0x10000u32), (8, 0x70000), (12, 0x90000), (16, 0x200000)] {
            info_v2[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        let mut id_v2 = [0u8; 44];
        for (off, val) in [
            (0, 2u32),
            (4, 2),
            (8, 1414742917),
            (12, 1),
            (16, 1),
            (24, 0x200000),
            (28, 0x200000),
            (32, 0x170000),
        ] {
            id_v2[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        let selected_v2 = loaded.select_for_device(&info_v2, &id_v2).unwrap();
        assert_eq!(selected_v2.info.layout, "ble-v2");
        assert_eq!(selected_v2.runtime_binary.as_deref(), Some(ble_v2_rt.as_slice()));

        // Select legacy device in IAP mode
        let mut info_leg = [0u8; 60];
        info_leg[0] = 1;
        info_leg[1] = 1;
        for (off, val) in [(4, 0x10000u32), (8, 0x30000), (12, 0x60000), (16, 0x180000)] {
            info_leg[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        let mut id_leg = [0u8; 44];
        for (off, val) in [
            (0, 2u32),
            (4, 2),
            (8, 1414742876),
            (12, 1),
            (16, 1),
            (24, 0x180000),
            (28, 0x180000),
            (32, 0x220000),
        ] {
            id_leg[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        let selected_leg = loaded.select_for_device(&info_leg, &id_leg).unwrap();
        assert_eq!(selected_leg.info.layout, "legacy");
        assert_eq!(selected_leg.runtime_binary.as_deref(), Some(legacy_rt.as_slice()));

        // Reject unknown boot_profile_id
        id_v2[8..12].copy_from_slice(&1414742916u32.to_le_bytes());
        assert!(loaded.select_for_device(&info_v2, &id_v2).is_err());

        // Reject bundle with unexpected extra file
        let mut with_extra = entries;
        with_extra.push(("blobs/extra.bin".into(), b"extra".to_vec(), false));
        assert!(parse_and_verify_local_package("bad.zip".into(), &build_zip(&with_extra)).is_err());
    }

    #[test]
    fn parses_dual_layout_sdk_v2_archive_and_verifies_checksums() {
        let legacy_rt = build_valid_esp32c3_image(b"sdk-v2-legacy-runtime-r89");
        let ble_v2_rt = build_valid_esp32c3_image(b"sdk-v2-ble-v2-runtime-r89");
        let legacy_ram = 0x3fca_5af0u32;
        let ble_v2_ram = 0x3fca_5570u32;
        let legacy_app = build_valid_xapp(0x0001_0036, 0x3, legacy_ram, 0x1001, 162);
        let ble_v2_app = build_valid_xapp(0x0001_0036, 0x3, ble_v2_ram, 0x1001, 162);

        let legacy_rt_sha = sha256_hex(&legacy_rt);
        let ble_v2_rt_sha = sha256_hex(&ble_v2_rt);
        let legacy_app_sha = sha256_hex(&legacy_app);
        let ble_v2_app_sha = sha256_hex(&ble_v2_app);

        let sdk_v2 = serde_json::json!({
            "format_version": 2,
            "layouts": {
                "legacy": {
                    "format_version": 1,
                    "firmware_directory": "firmware/legacy",
                    "ram_base": legacy_ram,
                    "runtime_sha256": legacy_rt_sha,
                    "profile": {
                        "layout": "legacy",
                        "profile_id": 1414742915u32,
                        "boot_profile_id": 1414742890u32,
                        "compatible_boot_profiles": [1414742876u32],
                        "legacy_identity_profiles": {},
                        "iap_partition_size": 0x30000u32,
                        "runtime_address": 0x60000u32,
                        "runtime_partition_size": 0x3a0000u32,
                        "runtime_region_size": 0x180000u32,
                        "app_region_offset": 0x180000u32,
                        "app_region_size": 0x220000u32,
                        "api_version": 65592u32
                    }
                },
                "ble-v2": {
                    "format_version": 1,
                    "firmware_directory": "firmware/ble-v2",
                    "ram_base": ble_v2_ram,
                    "runtime_sha256": ble_v2_rt_sha,
                    "profile": {
                        "layout": "ble-v2",
                        "profile_id": 1414742917u32,
                        "boot_profile_id": 1414742917u32,
                        "compatible_boot_profiles": [],
                        "legacy_identity_profiles": {},
                        "iap_partition_size": 0x70000u32,
                        "runtime_address": 0x90000u32,
                        "runtime_partition_size": 0x370000u32,
                        "runtime_region_size": 0x200000u32,
                        "app_region_offset": 0x200000u32,
                        "app_region_size": 0x170000u32,
                        "api_version": 65592u32
                    }
                }
            }
        });
        let legacy_rt_meta = serde_json::json!({
            "target": "esp32c3",
            "board": "tinyspec-c3",
            "profile": 1414742915u32,
            "runtime_version": "r89",
            "sha256": legacy_rt_sha
        });
        let ble_v2_rt_meta = serde_json::json!({
            "target": "esp32c3",
            "board": "tinyspec-c3",
            "profile": 1414742917u32,
            "runtime_version": "r89",
            "sha256": ble_v2_rt_sha
        });
        let legacy_app_meta = serde_json::json!({
            "target": "esp32c3",
            "board": "tinyspec-c3",
            "profile": 1414742915u32,
            "size": legacy_app.len(),
            "ram_base": legacy_ram,
            "sha256": legacy_app_sha,
            "runtime_sha256": legacy_rt_sha,
            "manifest": {
                "app_id": "0x1001",
                "app_version": 162,
                "min_runtime_api": "0x00010036"
            }
        });
        let ble_v2_app_meta = serde_json::json!({
            "target": "esp32c3",
            "board": "tinyspec-c3",
            "profile": 1414742917u32,
            "size": ble_v2_app.len(),
            "ram_base": ble_v2_ram,
            "sha256": ble_v2_app_sha,
            "runtime_sha256": ble_v2_rt_sha,
            "manifest": {
                "app_id": "0x1001",
                "app_version": 162,
                "min_runtime_api": "0x00010036"
            }
        });

        let raw_files: Vec<(&str, Vec<u8>)> = vec![
            ("sdk.json", serde_json::to_vec(&sdk_v2).unwrap()),
            ("firmware/legacy/runtime-build.json", serde_json::to_vec(&legacy_rt_meta).unwrap()),
            ("firmware/legacy/app-package.json", serde_json::to_vec(&legacy_app_meta).unwrap()),
            ("firmware/legacy/tinyspec_runtime.bin", legacy_rt.clone()),
            ("firmware/legacy/hello.xapp", legacy_app.clone()),
            ("firmware/ble-v2/runtime-build.json", serde_json::to_vec(&ble_v2_rt_meta).unwrap()),
            ("firmware/ble-v2/app-package.json", serde_json::to_vec(&ble_v2_app_meta).unwrap()),
            ("firmware/ble-v2/tinyspec_runtime.bin", ble_v2_rt.clone()),
            ("firmware/ble-v2/hello.xapp", ble_v2_app.clone()),
        ];
        let mut sums = serde_json::Map::new();
        for (rel, data) in &raw_files {
            sums.insert((*rel).to_string(), serde_json::Value::String(sha256_hex(data)));
        }
        let mut zip_entries: Vec<(String, Vec<u8>, bool)> = raw_files
            .into_iter()
            .map(|(rel, data)| (format!("tinySpec-v2.0/{rel}"), data, true))
            .collect();
        zip_entries.push((
            "tinySpec-v2.0/SHA256SUMS.json".into(),
            serde_json::to_vec(&sums).unwrap(),
            true,
        ));

        let loaded =
            parse_and_verify_local_package("tinySpec-v2.0.zip".into(), &build_zip(&zip_entries))
                .unwrap();
        assert_eq!(loaded.info.package_kind, "sdk");
        assert_eq!(loaded.info.release.tag, "v2.0");
        assert!(loaded.info.checksums_verified);
        assert_eq!(loaded.variants.len(), 2);
        assert_eq!(loaded.info.release.layouts.len(), 2);
        assert_eq!(loaded.variants[0].info.layout, "legacy");
        assert_eq!(loaded.variants[1].info.layout, "ble-v2");

        // Verify device layout selection picks ble-v2 binary for ble-v2 device
        let mut info_v2 = [0u8; 60];
        info_v2[0] = 1;
        info_v2[1] = 1;
        for (off, val) in [(4, 0x10000u32), (8, 0x70000), (12, 0x90000), (16, 0x200000)] {
            info_v2[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        let mut id_v2 = [0u8; 44];
        for (off, val) in [
            (0, 2u32),
            (4, 2),
            (8, 1414742917),
            (12, 1),
            (16, 1),
            (24, 0x200000),
            (28, 0x200000),
            (32, 0x170000),
        ] {
            id_v2[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        let picked = loaded.select_for_device(&info_v2, &id_v2).unwrap();
        assert_eq!(picked.info.layout, "ble-v2");
        assert_eq!(picked.runtime_binary.as_deref(), Some(ble_v2_rt.as_slice()));
        assert_eq!(picked.app_binary.as_deref(), Some(ble_v2_app.as_slice()));

        // Tamper with ble-v2 runtime binary and ensure SHA256SUMS rejects it
        let mut tampered = zip_entries;
        let idx = tampered
            .iter()
            .position(|(name, _, _)| name.ends_with("firmware/ble-v2/tinyspec_runtime.bin"))
            .unwrap();
        tampered[idx].1[0] ^= 0xff;
        assert!(parse_and_verify_local_package("tampered.zip".into(), &build_zip(&tampered)).is_err());
    }
}
