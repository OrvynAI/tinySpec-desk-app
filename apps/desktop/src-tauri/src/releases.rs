use crate::measurement::MeasurementState;
use device_core::{RuntimeQuery, RuntimeTransport};
use reqwest::{redirect, Client, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::Ipv4Addr,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, State};
use tinyspec_transports::usb::{self, UsbLink};
use tokio::{sync::Mutex, time::sleep};

#[cfg(any(target_os = "macos", target_os = "windows"))]
use {
    tinyspec_driver::{SERVICE_UUID, UPDATE_UUID, VALUE_UUID},
    tinyspec_transports::ble::{BleScan, BleUpgradeLink},
};

const MAX_APP_BYTES: usize = 1024 * 1024;
const MAX_RUNTIME_BYTES: usize = 2 * 1024 * 1024;
const MAX_METADATA_BYTES: usize = 128 * 1024;
const USB_CHUNK_BYTES: usize = 1024;
const WIRELESS_CHUNK_BYTES: usize = 236;
const PROGRESS_EVENT: &str = "firmware-update-progress";

pub type UpgradeLock = Mutex<()>;

struct Repository {
    name: &'static str,
    release: &'static str,
    tags: &'static str,
    files: &'static str,
    feed: Option<&'static str>,
}

const REPOSITORIES: [Repository; 2] = [
    Repository {
        name: "GitHub",
        release: "https://api.github.com/repos/OrvynAI/tinySpec/releases/latest",
        tags: "https://github.com/OrvynAI/tinySpec/releases/tag",
        files: "https://raw.githubusercontent.com/OrvynAI/tinySpec",
        feed: Some("https://github.com/OrvynAI/tinySpec/releases.atom"),
    },
    Repository {
        name: "Gitee",
        release: "https://gitee.com/api/v5/repos/orvyn/tinySpec/releases/latest",
        tags: "https://gitee.com/orvyn/tinySpec/releases/tag",
        files: "https://gitee.com/orvyn/tinySpec/raw",
        feed: None,
    },
];

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    name: Option<String>,
    published_at: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
}

#[derive(Deserialize)]
struct RuntimeMetadata {
    target: String,
    board: String,
    profile: u32,
    runtime_version: String,
    sha256: String,
}

#[derive(Deserialize)]
struct AppManifest {
    app_version: u32,
    min_runtime_api: String,
    app_id: String,
}

#[derive(Deserialize)]
struct AppMetadata {
    target: String,
    board: String,
    profile: u32,
    size: u32,
    ram_base: u32,
    sha256: String,
    runtime_sha256: String,
    manifest: AppManifest,
}

#[derive(Clone, Deserialize)]
struct SdkProfile {
    profile_id: u32,
    boot_profile_id: u32,
    #[serde(default)]
    compatible_boot_profiles: Vec<u32>,
    #[serde(default)]
    legacy_identity_profiles: HashMap<String, u32>,
    iap_partition_size: u32,
    runtime_address: u32,
    runtime_partition_size: u32,
    runtime_region_size: u32,
    app_region_offset: u32,
    app_region_size: u32,
    api_version: u32,
}

#[derive(Deserialize)]
struct SdkJson {
    format_version: u32,
    profile: SdkProfile,
    ram_base: u32,
    runtime_sha256: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SdkRelease {
    tag: String,
    name: Option<String>,
    published_at: Option<String>,
    release_url: String,
    runtime_version: String,
    runtime_sha256: String,
    app_version: u32,
    min_runtime_api: String,
    api_version: u32,
    boot_profile_id: u32,
    profile: u32,
    package_bytes: u32,
    package_sha256: String,
    #[serde(skip)]
    app_id: u32,
    #[serde(skip)]
    ram_base: u32,
    #[serde(skip)]
    sdk_profile: Option<SdkProfile>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryStatus {
    name: &'static str,
    release: Option<SdkRelease>,
    error: Option<&'static str>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateProgress {
    transport: &'static str,
    target: &'static str,
    stage: &'static str,
    sent_bytes: usize,
    total_bytes: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbUpdateTarget {
    path: String,
    usb_serial: Option<String>,
    device_serial: Option<String>,
    mode: &'static str,
    version: Option<String>,
    boot_profile_id: Option<u32>,
    api_version: Option<u32>,
    ram_base: Option<u32>,
    app_valid: Option<bool>,
    app_running: Option<bool>,
    app_version: Option<u32>,
    iap_protection_ready: Option<bool>,
    iap_protection_pending: Option<bool>,
    iap_protection_error: Option<u32>,
    iap_protection_status: Option<u32>,
    in_use_by_session: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInstallResult {
    runtime_version: String,
    api_version: u32,
    ram_base: u32,
    usb_path: String,
    app_preserved: bool,
}

fn emit_progress(
    app: &AppHandle,
    transport: &'static str,
    target: &'static str,
    stage: &'static str,
    sent_bytes: usize,
    total_bytes: usize,
) {
    let _ = app.emit(
        PROGRESS_EVENT,
        UpdateProgress {
            transport,
            target,
            stage,
            sent_bytes,
            total_bytes,
        },
    );
}

fn is_sha256(digest: &str) -> bool {
    digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn sha256_matches(bytes: &[u8], expected_hex: &str) -> bool {
    if !is_sha256(expected_hex) {
        return false;
    }
    let digest = Sha256::digest(bytes);
    digest.iter().enumerate().all(|(index, byte)| {
        u8::from_str_radix(&expected_hex[index * 2..index * 2 + 2], 16) == Ok(*byte)
    })
}

async fn metadata_bytes(client: &Client, url: &str) -> Result<Vec<u8>, &'static str> {
    for delay in [250, 750] {
        match metadata_bytes_once(client, url).await {
            Err(MetadataRequestError::Transient) => {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            result => return result.map_err(MetadataRequestError::code),
        }
    }
    metadata_bytes_once(client, url)
        .await
        .map_err(MetadataRequestError::code)
}

enum MetadataRequestError {
    Transient,
    Permanent(&'static str),
}

impl MetadataRequestError {
    fn code(self) -> &'static str {
        match self {
            Self::Transient => "network",
            Self::Permanent(code) => code,
        }
    }
}

async fn metadata_bytes_once(client: &Client, url: &str) -> Result<Vec<u8>, MetadataRequestError> {
    use MetadataRequestError::{Permanent, Transient};

    let mut response = client
        .get(url)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .map_err(|error| {
            #[cfg(test)]
            eprintln!("SDK metadata request failed: {error:?}");
            if error.is_timeout() || error.is_connect() || error.is_request() {
                Transient
            } else {
                Permanent("network")
            }
        })?;
    if !response.status().is_success() {
        #[cfg(test)]
        eprintln!(
            "SDK metadata returned {} for {}",
            response.status(),
            response.url().host_str().unwrap_or("unknown")
        );
        return Err(match response.status().as_u16() {
            404 => Permanent("missing"),
            408 | 500 | 502 | 503 | 504 => Transient,
            429 => Permanent("rateLimited"),
            403 if response
                .headers()
                .get("x-ratelimit-remaining")
                .is_some_and(|value| value == "0") =>
            {
                Permanent("rateLimited")
            }
            _ => Permanent("network"),
        });
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Transient)? {
        if chunk.len() > MAX_METADATA_BYTES - bytes.len() {
            return Err(Permanent("metadata"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn get_json<T: DeserializeOwned>(client: &Client, url: &str) -> Result<T, &'static str> {
    let bytes = metadata_bytes(client, url).await?;
    serde_json::from_slice(&bytes).map_err(|_error| {
        #[cfg(test)]
        eprintln!("SDK metadata payload failed: {_error}");
        "metadata"
    })
}

#[derive(Deserialize)]
struct ReleaseFeed {
    #[serde(rename = "entry", default)]
    entries: Vec<FeedEntry>,
}

#[derive(Deserialize)]
struct FeedEntry {
    title: Option<String>,
    #[serde(rename = "link", default)]
    links: Vec<FeedLink>,
}

#[derive(Deserialize)]
struct FeedLink {
    #[serde(rename = "@rel")]
    rel: String,
    #[serde(rename = "@href")]
    href: String,
}

fn parse_release_feed(bytes: &[u8], tags: &str) -> Result<Release, &'static str> {
    let feed: ReleaseFeed = quick_xml::de::from_reader(bytes).map_err(|_| "metadata")?;
    let prefix = format!("{tags}/");
    for entry in feed.entries {
        let tag = entry
            .links
            .iter()
            .filter(|link| link.rel == "alternate")
            .find_map(|link| link.href.strip_prefix(&prefix));
        if let Some(tag) = tag {
            let version = tag.strip_prefix('v').unwrap_or(tag);
            let stable = version.contains('.')
                && version
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
            if stable {
                return Ok(Release {
                    tag_name: tag.to_string(),
                    name: entry.title,
                    published_at: None,
                    prerelease: false,
                    draft: false,
                });
            }
        }
    }
    Err("missing")
}

async fn lookup(client: &Client, repository: &Repository) -> Result<SdkRelease, &'static str> {
    let release: Release = match get_json(client, repository.release).await {
        Ok(release) => release,
        Err("rateLimited") if repository.feed.is_some() => {
            let bytes = metadata_bytes(client, repository.feed.ok_or("rateLimited")?).await?;
            parse_release_feed(&bytes, repository.tags)?
        }
        Err(error) => return Err(error),
    };
    let tag = release.tag_name;
    if release.draft
        || release.prerelease
        || tag.is_empty()
        || tag.len() > 64
        || tag == "."
        || tag == ".."
        || !tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return Err("metadata");
    }
    let root = format!("{}/{tag}/firmware", repository.files);
    let runtime_url = format!("{root}/runtime-build.json");
    let app_url = format!("{root}/app-package.json");
    let sdk_url = format!("{}/{tag}/sdk.json", repository.files);
    let (runtime, app, sdk): (RuntimeMetadata, AppMetadata, SdkJson) = tokio::try_join!(
        get_json(client, &runtime_url),
        get_json(client, &app_url),
        get_json(client, &sdk_url),
    )?;
    if runtime.target != "esp32c3"
        || app.target != runtime.target
        || runtime.board != "tinyspec-c3"
        || app.board != runtime.board
        || runtime.profile != app.profile
        || runtime.sha256 != app.runtime_sha256
        || sdk.format_version != 1
        || sdk.profile.profile_id != runtime.profile
        || sdk.ram_base != app.ram_base
        || sdk.runtime_sha256 != runtime.sha256
        || sdk.profile.runtime_region_size < 24
        || sdk.profile.runtime_region_size as usize > MAX_RUNTIME_BYTES
        || !is_sha256(&runtime.sha256)
        || !is_sha256(&app.sha256)
        || app.size == 0
    {
        return Err("metadata");
    }
    let app_id = parse_hex(&app.manifest.app_id).ok_or("metadata")?;
    if parse_hex(&app.manifest.min_runtime_api).is_none() {
        return Err("metadata");
    }
    let api_version = sdk.profile.api_version;
    let boot_profile_id = sdk.profile.boot_profile_id;
    Ok(SdkRelease {
        release_url: format!("{}/{tag}", repository.tags),
        tag,
        name: release.name,
        published_at: release.published_at,
        runtime_version: runtime.runtime_version,
        runtime_sha256: runtime.sha256,
        app_version: app.manifest.app_version,
        min_runtime_api: app.manifest.min_runtime_api,
        api_version,
        boot_profile_id,
        profile: app.profile,
        package_bytes: app.size,
        package_sha256: app.sha256,
        app_id,
        ram_base: app.ram_base,
        sdk_profile: Some(sdk.profile),
    })
}

fn allowed_url(url: &Url) -> bool {
    url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some(
                "api.github.com"
                    | "github.com"
                    | "raw.githubusercontent.com"
                    | "gitee.com"
                    | "raw.giteeusercontent.com"
            )
        )
}

fn repository_client() -> Result<Client, String> {
    Client::builder()
        .user_agent("XANJEE-TinySpec-Studio")
        .timeout(Duration::from_secs(20))
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 4 && allowed_url(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn check_sdk_releases() -> Result<[RepositoryStatus; 2], String> {
    let client = repository_client()?;
    async fn status(client: &Client, repository: &Repository) -> RepositoryStatus {
        match lookup(client, repository).await {
            Ok(release) => RepositoryStatus {
                name: repository.name,
                release: Some(release),
                error: None,
            },
            Err(error) => RepositoryStatus {
                name: repository.name,
                release: None,
                error: Some(error),
            },
        }
    }
    let (github, gitee) = tokio::join!(
        status(&client, &REPOSITORIES[0]),
        status(&client, &REPOSITORIES[1])
    );
    Ok([github, gitee])
}

#[tauri::command]
pub fn open_sdk_releases(source: &str) -> Result<(), String> {
    let url = REPOSITORIES
        .iter()
        .find(|repository| repository.name == source)
        .and_then(|repository| repository.tags.strip_suffix("/tag"))
        .ok_or_else(|| "Unknown SDK release source".to_string())?;

    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer.exe"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener)
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn parse_hex(value: &str) -> Option<u32> {
    u32::from_str_radix(value.strip_prefix("0x")?, 16).ok()
}

fn word(data: &[u8], offset: usize) -> u32 {
    // The wire format lengths are checked before decoding any fields.
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

fn cstr_ascii(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8(bytes[..end].to_vec()).ok()
}

#[derive(PartialEq, Eq)]
struct Target {
    serial: [u8; 12],
    caps: u32,
}

fn validate_description(description: &[u8], expected_mode: u32) -> Result<[u8; 12], String> {
    if description.len() != 60
        || word(description, 0) != 1
        || &description[4..13] != b"tinySpec\0"
        || &description[20..32] != b"tinyspec-c3\0"
        || &description[36..44] != b"esp32c3\0"
        || !description[44..56].iter().all(u8::is_ascii_hexdigit)
        || word(description, 56) != expected_mode
    {
        return Err("Could not verify the instrument model and serial number".into());
    }
    Ok(description[44..56].try_into().unwrap())
}

async fn read_target_wifi(
    wifi: &Client,
    ip: Ipv4Addr,
    release: &SdkRelease,
) -> Result<Target, String> {
    use crate::queries::wifi_query;
    let info = wifi_query(wifi, ip, RuntimeQuery::RuntimeInfo, None).await?;
    let identity = wifi_query(wifi, ip, RuntimeQuery::Identity, None).await?;
    let app = wifi_query(wifi, ip, RuntimeQuery::AppInfo, None).await?;
    let caps = validate_target(&info, &identity, &app, release, false)?;
    let description = wifi_query(wifi, ip, RuntimeQuery::Description, None).await?;
    let serial = validate_description(&description, 2)?;
    Ok(Target { serial, caps })
}

fn validate_target(
    info: &[u8],
    identity: &[u8],
    app: &[u8],
    release: &SdkRelease,
    allow_empty_app: bool,
) -> Result<u32, String> {
    if info.len() != 60
        || info[..2] != [1, 2]
        || identity.len() != 44
        || app.len() != 28
        || !matches!(word(identity, 0), 1 | 2)
        || word(identity, 4) != 2
        || word(identity, 12) != 2
        || app[3] != 1
        || (!allow_empty_app && app[0] != 1)
    {
        return Err("The instrument did not report a supported Runtime and active App".into());
    }
    let app_valid = app[0] == 1;
    if app_valid {
        let current = word(app, 16);
        if release.app_version <= current {
            return Err(format!(
                "Installed App v{current}; SDK App v{} is not newer",
                release.app_version
            ));
        }
        if word(app, 12) != release.app_id {
            return Err(
                "The SDK App requires a different Runtime, App identity, or memory layout".into(),
            );
        }
    }
    let end = info[28..].iter().position(|&byte| byte == 0).unwrap_or(32);
    if info[28..28 + end] != *release.runtime_version.as_bytes()
        || word(identity, 40) != release.ram_base
        || release.app_id != 0x1001
        || word(app, 20) != word(identity, 36)
        || parse_hex(&release.min_runtime_api)
            .is_none_or(|api| api >> 16 != word(app, 20) >> 16 || api > word(app, 20))
        || release.package_bytes > word(app, 8)
    {
        return Err(
            "The SDK App requires a different Runtime, App identity, or memory layout".into(),
        );
    }
    Ok(word(app, 24))
}

fn validate_runtime_image(data: &[u8], runtime_region_size: u32) -> Result<(), String> {
    let max_size = runtime_region_size as usize;
    if data.len() < 24 || data.len() > max_size {
        return Err("Runtime image is empty or exceeds the Runtime Flash region".into());
    }
    let aligned = (data.len() + 4095) & !4095usize;
    if aligned > max_size {
        return Err("Sector-aligned Runtime image exceeds the Runtime Flash region".into());
    }
    if data[0] != 0xe9 || u16::from_le_bytes([data[12], data[13]]) != 5 {
        return Err("Runtime image is not a valid ESP32-C3 binary".into());
    }
    let segments = data[1];
    let hash_appended = data[23];
    if !(1..=16).contains(&segments) || hash_appended > 1 {
        return Err("Invalid ESP32-C3 image header".into());
    }
    let mut offset = 24usize;
    let mut checksum = 0xefu8;
    for _ in 0..segments {
        if offset + 8 > data.len() {
            return Err("Truncated Runtime image segment header".into());
        }
        let seg_size = word(data, offset + 4) as usize;
        offset += 8;
        if seg_size > data.len() - offset {
            return Err("Truncated or overflowing Runtime image segment".into());
        }
        for &byte in &data[offset..offset + seg_size] {
            checksum ^= byte;
        }
        offset += seg_size;
    }
    let end = (offset + 16) & !15usize;
    if end > data.len() || data[end - 1] != checksum {
        return Err("Runtime image XOR checksum verification failed".into());
    }
    let total = end + if hash_appended == 1 { 32 } else { 0 };
    if total != data.len() {
        return Err("Runtime image length does not match its segment table".into());
    }
    if hash_appended == 1 {
        let digest = Sha256::digest(&data[..end]);
        if digest.as_slice() != &data[end..] {
            return Err("Runtime image appended SHA-256 verification failed".into());
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
struct UsbBootIdentity {
    mode: u32,
    maintenance: u32,
    boot_profile: u32,
    api_version: u32,
    ram_base: u32,
    version: String,
}

fn validate_usb_boot_contract(
    info: &[u8],
    identity: &[u8],
    profile: &SdkProfile,
) -> Result<UsbBootIdentity, String> {
    if info.len() != 60 || info[0] != 1 {
        return Err("Unknown USB GET_INFO response layout".into());
    }
    if identity.len() != 44 {
        return Err("Missing versioned chip/profile identity".into());
    }
    let id_ver = word(identity, 0);
    let chip_tag = word(identity, 4);
    let raw_profile = word(identity, 8);
    let mode = word(identity, 12);
    let maintenance = word(identity, 16);
    let runtime_region = word(identity, 24);
    let app_offset = word(identity, 28);
    let app_region = word(identity, 32);
    let api_version = word(identity, 36);
    let ram_base = word(identity, 40);

    let boot_profile = match id_ver {
        2 => Some(raw_profile),
        1 => profile
            .legacy_identity_profiles
            .get(&raw_profile.to_string())
            .copied(),
        _ => None,
    };
    let compatible_profile = boot_profile.is_some_and(|bp| {
        bp == profile.boot_profile_id || profile.compatible_boot_profiles.contains(&bp)
    });
    if !compatible_profile
        || chip_tag != 2
        || !matches!(mode, 1 | 2)
        || mode != u32::from(info[1])
        || (runtime_region, app_offset, app_region)
            != (
                profile.runtime_region_size,
                profile.app_region_offset,
                profile.app_region_size,
            )
    {
        return Err(
            "Device boot_profile_id or Flash layout is incompatible with this SDK Runtime; update IAP via ROM download mode (iap-flash) first."
                .into(),
        );
    }
    let addresses = (
        word(info, 4),
        word(info, 8),
        word(info, 12),
        word(info, 16),
    );
    let expected = if mode == 1 {
        (
            0x10000,
            profile.iap_partition_size,
            profile.runtime_address,
            profile.runtime_region_size,
        )
    } else {
        (
            profile.runtime_address,
            profile.runtime_partition_size,
            0x10000,
            profile.iap_partition_size,
        )
    };
    if addresses != expected {
        return Err(
            "Device Flash partition addresses do not match this SDK layout; update IAP via iap-flash first."
                .into(),
        );
    }
    Ok(UsbBootIdentity {
        mode,
        maintenance,
        boot_profile: boot_profile.unwrap(),
        api_version,
        ram_base,
        version: cstr_ascii(&info[28..60]).unwrap_or_default(),
    })
}

async fn download_package(
    client: &Client,
    repository: &Repository,
    release: &SdkRelease,
    caps: u32,
) -> Result<Vec<u8>, String> {
    let expected = release.package_bytes as usize;
    if !(76..=MAX_APP_BYTES).contains(&expected) {
        return Err("Unexpected SDK package size".into());
    }
    let mut response = client
        .get(format!(
            "{}/{}/firmware/hello.xapp",
            repository.files, release.tag
        ))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?;
    let mut package = Vec::with_capacity(expected);
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if chunk.len() > expected - package.len() {
            return Err("SDK package is larger than its manifest".into());
        }
        package.extend_from_slice(&chunk);
    }
    if package.len() != expected
        || !sha256_matches(&package, &release.package_sha256)
        || package[..8] != [b'X', b'A', b'N', b'3', 3, 0, 76, 0]
        || word(&package, 8) != 2
        || Some(word(&package, 12)) != parse_hex(&release.min_runtime_api)
        || word(&package, 16) & !caps != 0
        || word(&package, 20) != release.package_bytes
        || word(&package, 56) != release.ram_base
        || word(&package, 68) != release.app_id
        || word(&package, 72) != release.app_version
    {
        return Err("SDK package checksum or header does not match the verified manifest".into());
    }
    Ok(package)
}

async fn download_runtime_binary(
    client: &Client,
    repository: &Repository,
    release: &SdkRelease,
    profile: &SdkProfile,
) -> Result<Vec<u8>, String> {
    let max_bytes = (profile.runtime_region_size as usize).min(MAX_RUNTIME_BYTES);
    let mut response = client
        .get(format!(
            "{}/{}/firmware/tinyspec_runtime.bin",
            repository.files, release.tag
        ))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?;
    let mut binary = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if chunk.len() > max_bytes.saturating_sub(binary.len()) {
            return Err("Runtime binary exceeds the device Runtime Flash region".into());
        }
        binary.extend_from_slice(&chunk);
    }
    if !sha256_matches(&binary, &release.runtime_sha256) {
        return Err("Runtime binary SHA-256 does not match the verified SDK manifest".into());
    }
    validate_runtime_image(&binary, profile.runtime_region_size)?;
    Ok(binary)
}

async fn usb_request(
    link: &mut UsbLink,
    command: u8,
    payload: &[u8],
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let reply = link
        .exchange(command, payload, timeout)
        .await
        .map_err(|error| error.to_string())?;
    if reply.status != 0 {
        return Err(format!(
            "USB command 0x{command:02x} rejected (status {})",
            reply.status
        ));
    }
    Ok(reply.data)
}

async fn open_usb_blocking(path: String) -> Result<UsbLink, String> {
    tokio::task::spawn_blocking(move || UsbLink::open(&path))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

fn find_usb_port_by_serial_or_path(
    preferred_path: &str,
    usb_serial: Option<&str>,
) -> Result<Option<String>, String> {
    let ports = usb::ports().map_err(|error| error.to_string())?;
    if let Some(serial) = usb_serial {
        let matches: Vec<_> = ports
            .iter()
            .filter(|port| port.serial_number.as_deref() == Some(serial))
            .map(|port| port.path.clone())
            .collect();
        if matches.len() > 1 {
            return Err(format!(
                "Ambiguous USB reconnect ports for serial {serial}: {}",
                matches.join(", ")
            ));
        }
        if let Some(found) = matches.into_iter().next() {
            return Ok(Some(found));
        }
    }
    Ok(ports
        .into_iter()
        .find(|port| port.path == preferred_path)
        .map(|port| port.path))
}

async fn wait_usb_mode(
    existing_link: Option<UsbLink>,
    preferred_path: &str,
    usb_serial: Option<&str>,
    profile: &SdkProfile,
    target_mode: u32,
    require_maintenance: bool,
    timeout: Duration,
) -> Result<(UsbLink, String, UsbBootIdentity), String> {
    let deadline = Instant::now() + timeout;
    let mut link = existing_link;
    let mut current_path = preferred_path.to_string();
    let mut last_error = String::from("no response");
    let mut last_blockers: Option<u32> = None;

    while Instant::now() < deadline {
        if link.is_none() {
            match find_usb_port_by_serial_or_path(&current_path, usb_serial)? {
                Some(path) => match open_usb_blocking(path.clone()).await {
                    Ok(opened) => {
                        current_path = path;
                        link = Some(opened);
                    }
                    Err(error) => {
                        last_error = error;
                        sleep(Duration::from_millis(200)).await;
                        continue;
                    }
                },
                None => {
                    last_error = "USB device has not re-enumerated".into();
                    sleep(Duration::from_millis(200)).await;
                    continue;
                }
            }
        }

        let probe_limit = Duration::from_millis(1200).min(deadline.saturating_duration_since(Instant::now()));
        if probe_limit.is_zero() {
            break;
        }
        let active = link.as_mut().unwrap();
        match (
            active.exchange(0x01, &[], probe_limit).await,
            active.exchange(0x02, &[], probe_limit).await,
        ) {
            (Ok(info), Ok(identity)) if info.status == 0 && identity.status == 0 => {
                match validate_usb_boot_contract(&info.data, &identity.data, profile) {
                    Ok(parsed) => {
                        if parsed.mode == target_mode
                            && (!require_maintenance || parsed.maintenance != 0)
                        {
                            return Ok((link.unwrap(), current_path, parsed));
                        }
                        if parsed.mode == 1 && target_mode == 2 {
                            if let Ok(boot) = active.exchange(0x03, &[], Duration::from_millis(800)).await {
                                if boot.status == 0 && boot.data.len() == 52 {
                                    last_blockers = Some(word(&boot.data, 48));
                                }
                            }
                        }
                        last_error = format!(
                            "device is in mode {} (maintenance={})",
                            parsed.mode, parsed.maintenance
                        );
                    }
                    Err(error) => return Err(error),
                }
            }
            (Err(err), _) | (_, Err(err)) => {
                last_error = err.to_string();
                if !last_error.contains("timed out") {
                    if let Some(mut old) = link.take() {
                        old.close();
                    }
                }
            }
            (Ok(info), Ok(identity)) => {
                last_error = format!(
                    "unexpected status info={} identity={}",
                    info.status, identity.status
                );
            }
        }
        sleep(Duration::from_millis(200)).await;
    }

    let target_name = if target_mode == 1 { "IAP" } else { "Runtime" };
    if let Some(blockers) = last_blockers {
        return Err(format!(
            "{target_name} did not become available within {}s (IAP blockers=0x{blockers:x}, last: {last_error})",
            timeout.as_secs()
        ));
    }
    Err(format!(
        "{target_name} did not become available within {}s ({last_error})",
        timeout.as_secs()
    ))
}

async fn stop_usb_app(link: &mut UsbLink) -> Result<(), String> {
    let app_reply = link
        .exchange(0x40, &[], Duration::from_secs(3))
        .await
        .map_err(|error| error.to_string())?;
    if app_reply.status == 7 {
        // App subsystem failed to initialize; recovery must remain allowed.
        return Ok(());
    }
    if app_reply.status != 0 || app_reply.data.len() != 28 {
        return Err(format!("Failed to read App status ({})", app_reply.status));
    }
    if app_reply.data[1] == 0 {
        return Ok(());
    }
    let _ = usb_request(link, 0x45, &[], Duration::from_secs(3)).await?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let info = usb_request(link, 0x40, &[], Duration::from_secs(2)).await?;
        if info.len() == 28 && info[1] == 0 {
            return Ok(());
        }
        sleep(Duration::from_millis(120)).await;
    }
    Err("App STOP timed out; Flash was not modified".into())
}

async fn check_iap_protection(link: &mut UsbLink) -> Result<(), String> {
    let reply = link
        .exchange(0x18, &[], Duration::from_secs(3))
        .await
        .map_err(|error| error.to_string())?;
    if reply.status == 5 {
        // Older IAP without 0x18 protection query.
        return Ok(());
    }
    if reply.status != 0 || !matches!(reply.data.len(), 16 | 20) {
        return Err(format!(
            "Failed to query IAP Flash protection (status {}, len {})",
            reply.status,
            reply.data.len()
        ));
    }
    let version = word(&reply.data, 0);
    let ready = word(&reply.data, 4) != 0;
    let status_reg = word(&reply.data, 8);
    let error_code = word(&reply.data, 12);
    let pending = version == 2 && reply.data.len() == 20 && word(&reply.data, 16) != 0;
    if !ready && !pending {
        return Err(format!(
            "IAP Flash protection failed (error={error_code}, SR=0x{status_reg:04x}); IAP blocks Runtime installation."
        ));
    }
    Ok(())
}

#[tauri::command]
pub async fn list_usb_update_targets(
    state: State<'_, MeasurementState>,
) -> Result<Vec<UsbUpdateTarget>, String> {
    let ports = usb::ports().map_err(|error| error.to_string())?;
    let active_usb = {
        let guard = state.lock().await;
        guard.connected_usb_path().map(str::to_string)
    };

    let mut targets = Vec::new();
    for port in ports {
        let in_use = active_usb.as_deref() == Some(port.path.as_str());
        if in_use {
            let mut guard = state.lock().await;
            let limit = Duration::from_secs(2);
            let info = guard.query_runtime(RuntimeQuery::RuntimeInfo, None, limit).await.ok();
            let identity = guard.query_runtime(RuntimeQuery::Identity, None, limit).await.ok();
            let app = guard.query_runtime(RuntimeQuery::AppInfo, None, limit).await.ok();
            let desc = guard.query_runtime(RuntimeQuery::Description, None, limit).await.ok();
            targets.push(UsbUpdateTarget {
                path: port.path,
                usb_serial: port.serial_number,
                device_serial: desc
                    .as_deref()
                    .and_then(|d| validate_description(d, 2).ok())
                    .and_then(|s| String::from_utf8(s.to_vec()).ok()),
                mode: "runtime",
                version: info.as_deref().filter(|d| d.len() == 60).and_then(|d| cstr_ascii(&d[28..60])),
                boot_profile_id: identity.as_deref().filter(|d| d.len() == 44).map(|d| word(d, 8)),
                api_version: identity.as_deref().filter(|d| d.len() == 44).map(|d| word(d, 36)),
                ram_base: identity.as_deref().filter(|d| d.len() == 44).map(|d| word(d, 40)),
                app_valid: app.as_deref().filter(|d| d.len() == 28).map(|d| d[0] != 0),
                app_running: app.as_deref().filter(|d| d.len() == 28).map(|d| d[1] != 0),
                app_version: app
                    .as_deref()
                    .filter(|d| d.len() == 28 && d[0] != 0)
                    .map(|d| word(d, 16)),
                iap_protection_ready: None,
                iap_protection_pending: None,
                iap_protection_error: None,
                iap_protection_status: None,
                in_use_by_session: true,
            });
            continue;
        }

        let Ok(mut link) = open_usb_blocking(port.path.clone()).await else {
            continue;
        };
        let limit = Duration::from_millis(1200);
        let Ok(info_reply) = link.exchange(0x01, &[], limit).await else {
            continue;
        };
        if info_reply.status != 0 || info_reply.data.len() != 60 || info_reply.data[0] != 1 {
            continue;
        }
        let mode_byte = info_reply.data[1];
        let mode_str = match mode_byte {
            1 => "iap",
            2 => "runtime",
            _ => "unknown",
        };
        let version = cstr_ascii(&info_reply.data[28..60]);
        let identity = link
            .exchange(0x02, &[], limit)
            .await
            .ok()
            .filter(|r| r.status == 0 && r.data.len() == 44)
            .map(|r| r.data);
        let desc = link
            .exchange(0x04, &[], limit)
            .await
            .ok()
            .filter(|r| r.status == 0 && r.data.len() == 60)
            .map(|r| r.data);
        let device_serial = desc
            .as_deref()
            .and_then(|d| validate_description(d, u32::from(mode_byte)).ok())
            .and_then(|s| String::from_utf8(s.to_vec()).ok());

        let mut app_valid = None;
        let mut app_running = None;
        let mut app_version = None;
        let mut prot_ready = None;
        let mut prot_pending = None;
        let mut prot_error = None;
        let mut prot_status = None;

        if mode_byte == 2 {
            if let Ok(app_reply) = link.exchange(0x40, &[], limit).await {
                if app_reply.status == 0 && app_reply.data.len() == 28 {
                    app_valid = Some(app_reply.data[0] != 0);
                    app_running = Some(app_reply.data[1] != 0);
                    if app_reply.data[0] != 0 {
                        app_version = Some(word(&app_reply.data, 16));
                    }
                }
            }
        } else if mode_byte == 1 {
            if let Ok(prot_reply) = link.exchange(0x18, &[], limit).await {
                if prot_reply.status == 0 && matches!(prot_reply.data.len(), 16 | 20) {
                    let ver = word(&prot_reply.data, 0);
                    prot_ready = Some(word(&prot_reply.data, 4) != 0);
                    prot_status = Some(word(&prot_reply.data, 8));
                    prot_error = Some(word(&prot_reply.data, 12));
                    prot_pending =
                        Some(ver == 2 && prot_reply.data.len() == 20 && word(&prot_reply.data, 16) != 0);
                }
            }
        }

        targets.push(UsbUpdateTarget {
            path: port.path,
            usb_serial: port.serial_number,
            device_serial,
            mode: mode_str,
            version,
            boot_profile_id: identity.as_deref().map(|d| word(d, 8)),
            api_version: identity
                .as_deref()
                .filter(|_| mode_byte == 2)
                .map(|d| word(d, 36)),
            ram_base: identity
                .as_deref()
                .filter(|_| mode_byte == 2)
                .map(|d| word(d, 40)),
            app_valid,
            app_running,
            app_version,
            iap_protection_ready: prot_ready,
            iap_protection_pending: prot_pending,
            iap_protection_error: prot_error,
            iap_protection_status: prot_status,
            in_use_by_session: false,
        });
    }
    Ok(targets)
}

#[tauri::command]
pub async fn install_sdk_runtime_usb(
    app: AppHandle,
    source: String,
    sdk_tag: String,
    runtime_sha256: String,
    usb_path: String,
    state: State<'_, MeasurementState>,
    lock: State<'_, UpgradeLock>,
) -> Result<RuntimeInstallResult, String> {
    let _guard = lock
        .try_lock()
        .map_err(|_| "An upgrade is already in progress".to_string())?;
    let repository = REPOSITORIES
        .iter()
        .find(|entry| entry.name == source)
        .ok_or_else(|| "Unknown SDK repository".to_string())?;
    let client = repository_client()?;
    emit_progress(&app, "USB", "runtime", "verifying", 0, 0);
    let release = lookup(&client, repository)
        .await
        .map_err(|error| format!("SDK lookup failed ({error})"))?;
    if release.tag != sdk_tag || release.runtime_sha256 != runtime_sha256 {
        return Err("The SDK release changed. Check releases again before installing.".into());
    }
    let profile = release
        .sdk_profile
        .clone()
        .ok_or_else(|| "Missing SDK profile metadata".to_string())?;

    emit_progress(&app, "USB", "runtime", "downloading", 0, 0);
    let binary = download_runtime_binary(&client, repository, &release, &profile).await?;
    let total_bytes = binary.len();

    // Release active measurement session if it holds the USB port.
    {
        let mut guard = state.lock().await;
        if guard.is_connected() {
            let _ = guard.disconnect().await;
            sleep(Duration::from_millis(150)).await;
        }
    }

    let usb_serial = usb::ports()
        .ok()
        .and_then(|ports| {
            ports
                .into_iter()
                .find(|port| port.path == usb_path)
                .and_then(|port| port.serial_number)
        });

    emit_progress(&app, "USB", "runtime", "enteringIap", 0, total_bytes);
    let mut link = open_usb_blocking(usb_path.clone()).await?;
    let info = usb_request(&mut link, 0x01, &[], Duration::from_secs(3)).await?;
    let identity = usb_request(&mut link, 0x02, &[], Duration::from_secs(3)).await?;
    let boot_id = validate_usb_boot_contract(&info, &identity, &profile)?;
    let initial_serial = link
        .exchange(0x04, &[], Duration::from_secs(3))
        .await
        .ok()
        .filter(|r| r.status == 0)
        .and_then(|r| validate_description(&r.data, boot_id.mode).ok());

    let mut current_path = usb_path;
    let mut iap_identity = boot_id;
    if iap_identity.mode == 2 {
        stop_usb_app(&mut link).await?;
        let _ = usb_request(&mut link, 0x20, &[], Duration::from_secs(5)).await?;
        sleep(Duration::from_millis(350)).await;
        let (reconnected, path, id) = wait_usb_mode(
            Some(link),
            &current_path,
            usb_serial.as_deref(),
            &profile,
            1,
            false,
            Duration::from_secs(18),
        )
        .await?;
        link = reconnected;
        current_path = path;
        iap_identity = id;
    }

    if iap_identity.maintenance == 0 {
        let _ = usb_request(&mut link, 0x16, &[], Duration::from_secs(5)).await?;
        sleep(Duration::from_millis(350)).await;
        let (reconnected, path, id) = wait_usb_mode(
            Some(link),
            &current_path,
            usb_serial.as_deref(),
            &profile,
            1,
            true,
            Duration::from_secs(18),
        )
        .await?;
        link = reconnected;
        current_path = path;
        iap_identity = id;
    }
    if iap_identity.mode != 1 || iap_identity.maintenance == 0 {
        return Err("IAP maintenance mode was not latched".into());
    }

    if let Some(expected_serial) = initial_serial {
        if let Ok(reply) = link.exchange(0x04, &[], Duration::from_secs(3)).await {
            if reply.status == 0 {
                let actual = validate_description(&reply.data, 1)?;
                if actual != expected_serial {
                    return Err("Connected USB instrument identity changed while entering IAP".into());
                }
            }
        }
    }

    check_iap_protection(&mut link).await?;

    let iap_entered = Instant::now();
    let crc = crc32fast::hash(&binary);
    let mut begin = Vec::with_capacity(12);
    begin.extend_from_slice(&(binary.len() as u32).to_le_bytes());
    begin.extend_from_slice(&crc.to_le_bytes());
    begin.extend_from_slice(&1u32.to_le_bytes());
    let _ = usb_request(&mut link, 0x10, &begin, Duration::from_secs(5)).await?;

    let transfer_result: Result<(), String> = async {
        emit_progress(&app, "USB", "runtime", "erasing", 0, total_bytes);
        let _ = usb_request(&mut link, 0x11, &[], Duration::from_secs(30)).await?;

        emit_progress(&app, "USB", "runtime", "writing", 0, total_bytes);
        let mut last_emit = Instant::now();
        for (index, chunk) in binary.chunks(USB_CHUNK_BYTES).enumerate() {
            let offset = index * USB_CHUNK_BYTES;
            let mut payload = Vec::with_capacity(4 + chunk.len());
            payload.extend_from_slice(&(offset as u32).to_le_bytes());
            payload.extend_from_slice(chunk);
            let _ = usb_request(&mut link, 0x12, &payload, Duration::from_secs(10)).await?;
            let sent = offset + chunk.len();
            if sent == total_bytes || last_emit.elapsed() >= Duration::from_millis(120) {
                emit_progress(&app, "USB", "runtime", "writing", sent, total_bytes);
                last_emit = Instant::now();
            }
        }

        emit_progress(&app, "USB", "runtime", "committing", total_bytes, total_bytes);
        let _ = usb_request(&mut link, 0x13, &[], Duration::from_secs(30)).await?;
        let _ = usb_request(&mut link, 0x14, &[], Duration::from_secs(30)).await?;
        Ok(())
    }
    .await;

    if let Err(error) = transfer_result {
        let _ = link.exchange(0x17, &[], Duration::from_secs(2)).await;
        return Err(error);
    }

    // Ensure IAP's ~2s recovery window has elapsed before requesting Runtime startup.
    let elapsed = iap_entered.elapsed();
    if elapsed < Duration::from_millis(2100) {
        sleep(Duration::from_millis(2100) - elapsed).await;
    }

    emit_progress(&app, "USB", "runtime", "restarting", total_bytes, total_bytes);
    let _ = usb_request(&mut link, 0x15, &[], Duration::from_secs(5)).await?;
    sleep(Duration::from_millis(350)).await;

    let (mut runtime_link, final_path, started) = wait_usb_mode(
        Some(link),
        &current_path,
        usb_serial.as_deref(),
        &profile,
        2,
        false,
        Duration::from_secs(18),
    )
    .await
    .map_err(|error| {
        format!(
            "Runtime was installed and verified (App slot preserved), but startup could not be confirmed: {error}"
        )
    })?;
    runtime_link.close();

    if !release.runtime_version.is_empty() && started.version != release.runtime_version {
        return Err(format!(
            "Runtime version mismatch after reboot: expected {}, device reports {}",
            release.runtime_version, started.version
        ));
    }
    if started.api_version != profile.api_version || started.ram_base != release.ram_base {
        return Err(
            "Runtime started, but reported API or RAM layout does not match the SDK release".into(),
        );
    }

    Ok(RuntimeInstallResult {
        runtime_version: started.version,
        api_version: started.api_version,
        ram_base: started.ram_base,
        usb_path: final_path,
        app_preserved: true,
    })
}

#[tauri::command]
pub async fn install_sdk_app_usb(
    app: AppHandle,
    source: String,
    sdk_tag: String,
    package_sha256: String,
    usb_path: String,
    state: State<'_, MeasurementState>,
    lock: State<'_, UpgradeLock>,
) -> Result<u32, String> {
    let _guard = lock
        .try_lock()
        .map_err(|_| "An upgrade is already in progress".to_string())?;
    let repository = REPOSITORIES
        .iter()
        .find(|entry| entry.name == source)
        .ok_or_else(|| "Unknown SDK repository".to_string())?;
    let client = repository_client()?;
    emit_progress(&app, "USB", "app", "verifying", 0, 0);
    let release = lookup(&client, repository)
        .await
        .map_err(|error| format!("SDK lookup failed ({error})"))?;
    if release.tag != sdk_tag || release.package_sha256 != package_sha256 {
        return Err("The SDK release changed. Check releases again before installing.".into());
    }

    // Release active measurement session if it holds the USB port.
    {
        let mut guard = state.lock().await;
        if guard.is_connected() {
            let _ = guard.disconnect().await;
            sleep(Duration::from_millis(150)).await;
        }
    }

    let mut link = open_usb_blocking(usb_path).await?;
    let info = usb_request(&mut link, 0x01, &[], Duration::from_secs(3)).await?;
    if info.len() == 60 && info[1] == 1 {
        return Err("Instrument is in IAP mode; install or start Runtime first.".into());
    }
    let identity = usb_request(&mut link, 0x02, &[], Duration::from_secs(3)).await?;
    let app_info = usb_request(&mut link, 0x40, &[], Duration::from_secs(3)).await?;
    let caps = validate_target(&info, &identity, &app_info, &release, true)?;
    let desc = usb_request(&mut link, 0x04, &[], Duration::from_secs(3)).await?;
    let serial = validate_description(&desc, 2)?;

    emit_progress(&app, "USB", "app", "downloading", 0, release.package_bytes as usize);
    let package = download_package(&client, repository, &release, caps).await?;
    let total_bytes = package.len();

    // Confirm the connected board has not changed during download.
    let desc_after = usb_request(&mut link, 0x04, &[], Duration::from_secs(3)).await?;
    if validate_description(&desc_after, 2)? != serial {
        return Err("The connected USB instrument changed during download".into());
    }

    emit_progress(&app, "USB", "app", "verifying", 0, total_bytes);
    stop_usb_app(&mut link).await?;

    let mut begin = Vec::with_capacity(8);
    begin.extend_from_slice(&(package.len() as u32).to_le_bytes());
    begin.extend_from_slice(&crc32fast::hash(&package).to_le_bytes());
    let _ = usb_request(&mut link, 0x41, &begin, Duration::from_secs(5)).await?;

    let write_result: Result<(), String> = async {
        emit_progress(&app, "USB", "app", "writing", 0, total_bytes);
        let mut last_emit = Instant::now();
        for (index, chunk) in package.chunks(USB_CHUNK_BYTES).enumerate() {
            let offset = index * USB_CHUNK_BYTES;
            let mut payload = Vec::with_capacity(4 + chunk.len());
            payload.extend_from_slice(&(offset as u32).to_le_bytes());
            payload.extend_from_slice(chunk);
            let _ = usb_request(&mut link, 0x42, &payload, Duration::from_secs(30)).await?;
            let sent = offset + chunk.len();
            if sent == total_bytes || last_emit.elapsed() >= Duration::from_millis(120) {
                emit_progress(&app, "USB", "app", "writing", sent, total_bytes);
                last_emit = Instant::now();
            }
        }
        emit_progress(&app, "USB", "app", "committing", total_bytes, total_bytes);
        let _ = usb_request(&mut link, 0x43, &[], Duration::from_secs(30)).await?;
        Ok(())
    }
    .await;

    if let Err(error) = write_result {
        let _ = link.exchange(0x47, &[], Duration::from_secs(2)).await;
        return Err(error);
    }

    let committed = usb_request(&mut link, 0x40, &[], Duration::from_secs(5)).await?;
    if committed.len() != 28
        || committed[0] != 1
        || word(&committed, 12) != release.app_id
        || word(&committed, 16) != release.app_version
    {
        return Err("App commit identity mismatch after USB write".into());
    }

    emit_progress(&app, "USB", "app", "restarting", total_bytes, total_bytes);
    if committed[1] == 0 {
        let _ = usb_request(&mut link, 0x44, &[], Duration::from_secs(30)).await?;
    }
    let started = usb_request(&mut link, 0x40, &[], Duration::from_secs(5)).await?;
    link.close();
    if started.len() != 28 || started[1] != 1 {
        return Err("App was committed over USB, but did not remain running".into());
    }

    Ok(release.app_version)
}

struct WifiInstaller<'a> {
    client: &'a Client,
    ip: Ipv4Addr,
    sequence: u16,
}

impl WifiInstaller<'_> {
    async fn command(&mut self, op: u8, data: &[u8]) -> Result<(), String> {
        self.sequence = self.sequence.wrapping_add(1);
        if self.sequence == 0 {
            self.sequence = 1;
        }
        let [low, high] = self.sequence.to_le_bytes();
        let header = [1, op, low, high];
        let mut body = header.to_vec();
        body.extend_from_slice(data);
        let mut response = self
            .client
            .post(format!("http://{}:8080/command", self.ip))
            .timeout(Duration::from_secs(16))
            .header("Content-Type", "application/octet-stream")
            .body(body)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| error.to_string())?;
        let mut reply = Vec::with_capacity(5);
        while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
            if chunk.len() > 5 - reply.len() {
                return Err("Invalid wireless update reply size".into());
            }
            reply.extend_from_slice(&chunk);
        }
        if reply.len() != 5 || reply[..4] != header {
            return Err("Invalid wireless update response".into());
        }
        if reply[4] != 0 {
            return Err(format!(
                "Instrument rejected update command {op} ({})",
                reply[4]
            ));
        }
        Ok(())
    }

    async fn transfer(&mut self, app: &AppHandle, package: &[u8]) -> Result<(), String> {
        let total = package.len();
        let mut begin = (total as u32).to_le_bytes().to_vec();
        begin.extend_from_slice(&crc32fast::hash(package).to_le_bytes());
        self.command(3, &begin).await?;
        emit_progress(app, "Wi-Fi", "app", "writing", 0, total);
        let mut last_emit = Instant::now();
        for (index, chunk) in package.chunks(WIRELESS_CHUNK_BYTES).enumerate() {
            let offset = index * WIRELESS_CHUNK_BYTES;
            let mut data = (offset as u32).to_le_bytes().to_vec();
            data.extend_from_slice(chunk);
            if let Err(error) = self.command(4, &data).await {
                let _ = self.command(6, &[]).await;
                return Err(error);
            }
            let sent = offset + chunk.len();
            if sent == total || last_emit.elapsed() >= Duration::from_millis(120) {
                emit_progress(app, "Wi-Fi", "app", "writing", sent, total);
                last_emit = Instant::now();
            }
        }
        emit_progress(app, "Wi-Fi", "app", "committing", total, total);
        // A lost commit response is ambiguous. Let the device finish rather
        // than replaying the commit or canceling a possibly successful install.
        self.command(5, &[]).await
    }
}

#[tauri::command]
pub async fn install_sdk_app_wifi(
    app: AppHandle,
    source: String,
    sdk_tag: String,
    package_sha256: String,
    wifi_ip: Ipv4Addr,
    wifi: State<'_, Client>,
    lock: State<'_, UpgradeLock>,
) -> Result<u32, String> {
    let _guard = lock
        .try_lock()
        .map_err(|_| "An upgrade is already in progress".to_string())?;
    let repository = REPOSITORIES
        .iter()
        .find(|entry| entry.name == source)
        .ok_or_else(|| "Unknown SDK repository".to_string())?;
    let client = repository_client()?;
    emit_progress(&app, "Wi-Fi", "app", "verifying", 0, 0);
    let release = lookup(&client, repository)
        .await
        .map_err(|error| format!("SDK lookup failed ({error})"))?;
    if release.tag != sdk_tag || release.package_sha256 != package_sha256 {
        return Err("The SDK release changed. Check releases again before installing.".into());
    }
    let target = read_target_wifi(&wifi, wifi_ip, &release).await?;
    emit_progress(&app, "Wi-Fi", "app", "downloading", 0, release.package_bytes as usize);
    let package = download_package(&client, repository, &release, target.caps).await?;
    if read_target_wifi(&wifi, wifi_ip, &release).await? != target {
        return Err("The connected instrument changed during download".into());
    }
    WifiInstaller {
        client: &wifi,
        ip: wifi_ip,
        sequence: 0,
    }
    .transfer(&app, &package)
    .await?;
    Ok(release.app_version)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
struct BleInstaller<'a> {
    link: &'a BleUpgradeLink,
    sequence: u16,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl BleInstaller<'_> {
    fn next_sequence(&mut self) -> u16 {
        self.sequence = self.sequence % 65535 + 1;
        self.sequence
    }

    async fn command(&mut self, op: u8, data: &[u8], timeout: Duration) -> Result<Vec<u8>, String> {
        let seq = self.next_sequence();
        let [low, high] = seq.to_le_bytes();
        let header = [1, op, low, high];
        let mut packet = Vec::with_capacity(4 + data.len());
        packet.extend_from_slice(&header);
        packet.extend_from_slice(data);
        let reply = self
            .link
            .exchange_update(&packet, timeout)
            .await
            .map_err(|error| error.to_string())?;
        if reply.len() < 5 || reply[..4] != header {
            return Err("Invalid BLE wireless update response".into());
        }
        if reply[4] != 0 {
            return Err(format!(
                "Instrument rejected BLE update command {op} ({})",
                reply[4]
            ));
        }
        Ok(reply[5..].to_vec())
    }

    async fn transfer(&mut self, app: &AppHandle, package: &[u8]) -> Result<(), String> {
        let total = package.len();
        let mut begin = Vec::with_capacity(8);
        begin.extend_from_slice(&(total as u32).to_le_bytes());
        begin.extend_from_slice(&crc32fast::hash(package).to_le_bytes());
        // Command 3 waits up to 10s for the running App to cooperatively exit.
        self.command(3, &begin, Duration::from_secs(30)).await?;
        emit_progress(app, "BLE", "app", "writing", 0, total);
        let mut last_emit = Instant::now();
        for (index, chunk) in package.chunks(WIRELESS_CHUNK_BYTES).enumerate() {
            let offset = index * WIRELESS_CHUNK_BYTES;
            let mut data = Vec::with_capacity(4 + chunk.len());
            data.extend_from_slice(&(offset as u32).to_le_bytes());
            data.extend_from_slice(chunk);
            if let Err(error) = self.command(4, &data, Duration::from_secs(15)).await {
                let _ = self.command(6, &[], Duration::from_secs(5)).await;
                return Err(error);
            }
            let sent = offset + chunk.len();
            if sent == total || last_emit.elapsed() >= Duration::from_millis(120) {
                emit_progress(app, "BLE", "app", "writing", sent, total);
                last_emit = Instant::now();
            }
        }
        emit_progress(app, "BLE", "app", "committing", total, total);
        let _ = self.command(5, &[], Duration::from_secs(30)).await?;
        Ok(())
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn ble_runtime_query_checked(
    runtime_link: &mut dyn RuntimeTransport,
    query: RuntimeQuery,
) -> Result<Vec<u8>, String> {
    let reply = runtime_link
        .query(query as u8, &[], Duration::from_secs(5))
        .await
        .map_err(|error| error.to_string())?;
    if reply.status != 0 {
        return Err(format!("BLE Runtime query rejected ({})", reply.status));
    }
    if reply.data.is_empty() {
        return Err("Empty BLE Runtime query response".into());
    }
    Ok(reply.data)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn read_target_ble(
    link: &BleUpgradeLink,
    installer: &mut BleInstaller<'_>,
    release: &SdkRelease,
) -> Result<Option<Target>, String> {
    if let Some(value_handle) = link.value_transport() {
        let mut runtime_link = tinyspec_driver::open_ble_runtime_link(
            Box::new(value_handle),
            Duration::from_secs(4),
        )
        .await
        .map_err(|error| error.to_string())?;
        let info = ble_runtime_query_checked(runtime_link.as_mut(), RuntimeQuery::RuntimeInfo).await?;
        let identity =
            ble_runtime_query_checked(runtime_link.as_mut(), RuntimeQuery::Identity).await?;
        let app_info =
            ble_runtime_query_checked(runtime_link.as_mut(), RuntimeQuery::AppInfo).await?;
        let caps = validate_target(&info, &identity, &app_info, release, true)?;
        let desc =
            ble_runtime_query_checked(runtime_link.as_mut(), RuntimeQuery::Description).await?;
        let serial = validate_description(&desc, 2)?;
        return Ok(Some(Target { serial, caps }));
    }
    // BLE recovery mode without the acquisition GATT characteristic: validate via update op 0 (APP_INFO).
    let app_info = installer.command(0, &[], Duration::from_secs(5)).await?;
    if app_info.len() != 28 || app_info[3] != 1 {
        return Err("BLE recovery endpoint did not report a valid App status layout".into());
    }
    let runtime_api = word(&app_info, 20);
    if release.app_id != 0x1001
        || parse_hex(&release.min_runtime_api)
            .is_none_or(|api| api >> 16 != runtime_api >> 16 || api > runtime_api)
        || release.package_bytes > word(&app_info, 8)
    {
        return Err("The SDK App is incompatible with this Runtime API or App capacity".into());
    }
    Ok(None)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[tauri::command]
pub async fn install_sdk_app_ble(
    app: AppHandle,
    source: String,
    sdk_tag: String,
    package_sha256: String,
    ble_id: String,
    state: State<'_, MeasurementState>,
    lock: State<'_, UpgradeLock>,
) -> Result<u32, String> {
    let _guard = lock
        .try_lock()
        .map_err(|_| "An upgrade is already in progress".to_string())?;
    let repository = REPOSITORIES
        .iter()
        .find(|entry| entry.name == source)
        .ok_or_else(|| "Unknown SDK repository".to_string())?;
    let client = repository_client()?;
    emit_progress(&app, "BLE", "app", "verifying", 0, 0);
    let release = lookup(&client, repository)
        .await
        .map_err(|error| format!("SDK lookup failed ({error})"))?;
    if release.tag != sdk_tag || release.package_sha256 != package_sha256 {
        return Err("The SDK release changed. Check releases again before installing.".into());
    }

    let endpoint = ble_id.strip_prefix("ble:").unwrap_or(&ble_id).to_string();
    let cached_scan = {
        let mut guard = state.lock().await;
        if guard.is_connected() {
            let _ = guard.disconnect().await;
            sleep(Duration::from_millis(500)).await;
        }
        guard.take_ble_scan()
    };

    let mut link = match cached_scan {
        Some(scan) => match scan
            .open_upgrade(&endpoint, SERVICE_UUID, VALUE_UUID, UPDATE_UUID)
            .await
        {
            Ok(opened) => opened,
            Err(_) => {
                let (fresh_scan, _) = BleScan::discover(Duration::from_secs(5))
                    .await
                    .map_err(|error| error.to_string())?;
                fresh_scan
                    .open_upgrade(&endpoint, SERVICE_UUID, VALUE_UUID, UPDATE_UUID)
                    .await
                    .map_err(|error| error.to_string())?
            }
        },
        None => {
            let (fresh_scan, _) = BleScan::discover(Duration::from_secs(5))
                .await
                .map_err(|error| error.to_string())?;
            fresh_scan
                .open_upgrade(&endpoint, SERVICE_UUID, VALUE_UUID, UPDATE_UUID)
                .await
                .map_err(|error| error.to_string())?
        }
    };

    let seed = (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(1)
        % 50000
        + 1) as u16;
    let result: Result<u32, String> = async {
        let mut installer = BleInstaller {
            link: &link,
            sequence: seed,
        };
        let target = read_target_ble(&link, &mut installer, &release).await?;
        let caps = match &target {
            Some(t) => t.caps,
            None => {
                let app_info = installer.command(0, &[], Duration::from_secs(5)).await?;
                word(&app_info, 24)
            }
        };
        emit_progress(&app, "BLE", "app", "downloading", 0, release.package_bytes as usize);
        let package = download_package(&client, repository, &release, caps).await?;
        if let Some(expected) = &target {
            if read_target_ble(&link, &mut installer, &release).await?.as_ref() != Some(expected) {
                return Err("The connected BLE instrument changed during download".into());
            }
        }
        installer.transfer(&app, &package).await?;
        Ok(release.app_version)
    }
    .await;

    let _ = link.close().await;
    result
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[tauri::command]
pub async fn install_sdk_app_ble(
    _app: AppHandle,
    _source: String,
    _sdk_tag: String,
    _package_sha256: String,
    _ble_id: String,
    _state: State<'_, MeasurementState>,
    _lock: State<'_, UpgradeLock>,
) -> Result<u32, String> {
    Err("BLE App updates are not supported on this platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profile() -> SdkProfile {
        SdkProfile {
            profile_id: 1414742893,
            boot_profile_id: 1414742887,
            compatible_boot_profiles: vec![1414742876],
            legacy_identity_profiles: HashMap::from([("1414742850".into(), 1414742835)]),
            iap_partition_size: 196_608,
            runtime_address: 393_216,
            runtime_partition_size: 3_801_088,
            runtime_region_size: 1_572_864,
            app_region_offset: 1_572_864,
            app_region_size: 2_228_224,
            api_version: 0x0001_002e,
        }
    }

    fn build_valid_esp32c3_image(payload: &[u8], append_sha256: bool) -> Vec<u8> {
        let mut image = vec![0u8; 24];
        image[0] = 0xe9;
        image[1] = 1; // 1 segment
        image[12..14].copy_from_slice(&5u16.to_le_bytes()); // ESP32-C3
        image[23] = u8::from(append_sha256);
        // Segment header: address + length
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
        if append_sha256 {
            let digest = Sha256::digest(&image);
            image.extend_from_slice(&digest);
        }
        image
    }

    #[test]
    fn refuses_downgrade_and_layout_mismatch_before_transfer() {
        let release = SdkRelease {
            tag: "v1.0".into(),
            name: None,
            published_at: None,
            release_url: String::new(),
            runtime_version: "r6".into(),
            runtime_sha256: String::new(),
            app_version: 94,
            min_runtime_api: "0x00010023".into(),
            api_version: 0x0001_0023,
            boot_profile_id: 1414742876,
            profile: 1414742881,
            package_bytes: 326705,
            package_sha256: String::new(),
            app_id: 0x1001,
            ram_base: 1070224112,
            sdk_profile: None,
        };
        let mut info = [0u8; 60];
        info[..2].copy_from_slice(&[1, 2]);
        info[28..30].copy_from_slice(b"r6");
        let mut identity = [0u8; 44];
        for (offset, value) in [
            (0, 2u32),
            (4, 2),
            (12, 2),
            (36, 0x10023),
            (40, release.ram_base),
        ] {
            identity[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let mut app = [0u8; 28];
        app[0] = 1;
        app[3] = 1;
        for (offset, value) in [
            (8, 500000u32),
            (12, 0x1001),
            (16, 106),
            (20, 0x10023),
            (24, 63),
        ] {
            app[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        assert!(validate_target(&info, &identity, &app, &release, false)
            .unwrap_err()
            .contains("not newer"));
        app[16..20].copy_from_slice(&93u32.to_le_bytes());
        assert_eq!(
            validate_target(&info, &identity, &app, &release, false).unwrap(),
            63
        );
        // Empty App slot (recovery after interrupted update) is allowed when allow_empty_app=true
        app[0] = 0;
        app[12..20].fill(0);
        assert!(validate_target(&info, &identity, &app, &release, false).is_err());
        assert_eq!(
            validate_target(&info, &identity, &app, &release, true).unwrap(),
            63
        );
        app[0] = 1;
        app[12..16].copy_from_slice(&0x1001u32.to_le_bytes());
        app[16..20].copy_from_slice(&93u32.to_le_bytes());
        identity[40] ^= 1;
        assert!(validate_target(&info, &identity, &app, &release, false)
            .unwrap_err()
            .contains("memory layout"));
    }

    #[test]
    fn validates_esp32c3_runtime_images_and_rejects_corrupt_or_wrong_chip() {
        let valid = build_valid_esp32c3_image(b"tinySpec-runtime-payload", true);
        assert!(validate_runtime_image(&valid, 1_572_864).is_ok());
        assert!(validate_runtime_image(&build_valid_esp32c3_image(b"abc", false), 1_572_864).is_ok());

        // Wrong chip_id
        let mut wrong_chip = valid.clone();
        wrong_chip[12] = 0;
        assert!(validate_runtime_image(&wrong_chip, 1_572_864).is_err());

        // Bad XOR checksum
        let mut bad_xor = valid.clone();
        bad_xor[valid.len() - 33] ^= 0xff;
        assert!(validate_runtime_image(&bad_xor, 1_572_864).is_err());

        // Bad SHA-256
        let mut bad_sha = valid.clone();
        *bad_sha.last_mut().unwrap() ^= 1;
        assert!(validate_runtime_image(&bad_sha, 1_572_864).is_err());

        // Exceeds runtime region size
        assert!(validate_runtime_image(&valid, 32).is_err());
    }

    #[test]
    fn validates_usb_boot_contract_for_iap_and_runtime() {
        let profile = sample_profile();
        let mut info = [0u8; 60];
        info[0] = 1;
        info[1] = 1; // IAP
        for (offset, val) in [
            (4, 0x10000u32),
            (8, profile.iap_partition_size),
            (12, profile.runtime_address),
            (16, profile.runtime_region_size),
        ] {
            info[offset..offset + 4].copy_from_slice(&val.to_le_bytes());
        }
        let mut identity = [0u8; 44];
        for (offset, val) in [
            (0, 2u32),
            (4, 2),
            (8, 1414742876), // compatible boot_profile_id
            (12, 1),         // IAP mode
            (16, 1),         // maintenance latched
            (24, profile.runtime_region_size),
            (28, profile.app_region_offset),
            (32, profile.app_region_size),
        ] {
            identity[offset..offset + 4].copy_from_slice(&val.to_le_bytes());
        }
        let parsed = validate_usb_boot_contract(&info, &identity, &profile).unwrap();
        assert_eq!(parsed.mode, 1);
        assert_eq!(parsed.maintenance, 1);
        assert_eq!(parsed.boot_profile, 1414742876);

        // Incompatible boot_profile_id rejected
        identity[8..12].copy_from_slice(&1414742861u32.to_le_bytes());
        assert!(validate_usb_boot_contract(&info, &identity, &profile)
            .unwrap_err()
            .contains("boot_profile_id"));
    }

    #[tokio::test]
    #[ignore = "contacts the public SDK repositories"]
    async fn public_sdk_mirrors_publish_matching_metadata() {
        let [github, gitee] = check_sdk_releases().await.unwrap();
        assert!(
            github.release.is_some(),
            "GitHub SDK error: {:?}",
            github.error
        );
        assert!(
            gitee.release.is_some(),
            "Gitee SDK error: {:?}",
            gitee.error
        );
        let first = github.release.unwrap();
        let second = gitee.release.expect("Gitee release");
        assert_eq!(first.tag, second.tag);
        assert_eq!(first.package_sha256, second.package_sha256);
    }
}
