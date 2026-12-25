use crate::app_update::LocalizedText;
use crate::measurement::MeasurementState;
use crate::sdk_package::{
    parse_and_verify_local_package, parse_and_verify_local_paths, percent_decode_header,
    LoadedLocalPackage, LocalSdkPackageInfo,
};
use device_core::{RuntimeQuery, RuntimeTransport};
use reqwest::{redirect, Client, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::Ipv4Addr,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{ipc::InvokeBody, AppHandle, Emitter, State};
use tinyspec_transports::usb::{self, UsbLink};
use tokio::{sync::Mutex, time::{sleep, timeout}};

#[cfg(any(target_os = "macos", target_os = "windows"))]
use {
    tinyspec_driver::{IAP_SERVICE_UUID, IAP_VALUE_UUID, SERVICE_UUID, UPDATE_UUID, VALUE_UUID},
    tinyspec_transports::ble::{BleIapLink, BleScan, BleUpgradeLink},
};

pub(crate) const MAX_APP_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_RUNTIME_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_METADATA_BYTES: usize = 128 * 1024;
const USB_CHUNK_BYTES: usize = 1024;
const WIRELESS_CHUNK_BYTES: usize = 236;
const PROGRESS_EVENT: &str = "firmware-update-progress";
const LOCAL_SOURCE: &str = "Local";
const COS_SOURCE: &str = "COS";
const COS_HOST: &str = "tinspec-1391837347.cos.ap-guangzhou.myqcloud.com";
const COS_INDEX_URL: &str =
    "https://tinspec-1391837347.cos.ap-guangzhou.myqcloud.com/firmware/latest.json";
const COS_INDEX_SCHEMA: &str = "tinyspec.firmware-index.v1";

pub type UpgradeLock = Mutex<()>;
pub type LocalSdkStore = Mutex<Option<LoadedLocalPackage>>;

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
pub(crate) struct RuntimeMetadata {
    pub(crate) target: String,
    pub(crate) board: String,
    pub(crate) profile: u32,
    pub(crate) runtime_version: String,
    pub(crate) sha256: String,
}

#[derive(Deserialize)]
pub(crate) struct AppManifest {
    pub(crate) app_version: u32,
    pub(crate) min_runtime_api: String,
    pub(crate) app_id: String,
}

#[derive(Deserialize)]
pub(crate) struct AppMetadata {
    pub(crate) target: String,
    pub(crate) board: String,
    pub(crate) profile: u32,
    pub(crate) size: u32,
    pub(crate) ram_base: u32,
    pub(crate) sha256: String,
    pub(crate) runtime_sha256: String,
    pub(crate) manifest: AppManifest,
}

#[derive(Clone, Deserialize)]
pub(crate) struct SdkProfile {
    #[serde(default)]
    pub(crate) layout: Option<String>,
    pub(crate) profile_id: u32,
    pub(crate) boot_profile_id: u32,
    #[serde(default)]
    pub(crate) compatible_boot_profiles: Vec<u32>,
    #[serde(default)]
    pub(crate) legacy_identity_profiles: HashMap<String, u32>,
    pub(crate) iap_partition_size: u32,
    pub(crate) runtime_address: u32,
    pub(crate) runtime_partition_size: u32,
    pub(crate) runtime_region_size: u32,
    pub(crate) app_region_offset: u32,
    pub(crate) app_region_size: u32,
    pub(crate) api_version: u32,
}

impl SdkProfile {
    pub(crate) fn resolved_layout(&self) -> &'static str {
        match self.layout.as_deref() {
            Some("ble-v2") => "ble-v2",
            Some("legacy") => "legacy",
            _ => match (
                self.iap_partition_size,
                self.runtime_address,
                self.runtime_partition_size,
                self.runtime_region_size,
                self.app_region_offset,
                self.app_region_size,
            ) {
                (0x70000, 0x90000, 0x370000, 0x200000, 0x200000, 0x170000) => "ble-v2",
                (0x30000, 0x60000, 0x3a0000, 0x180000, 0x180000, 0x220000) => "legacy",
                _ => "unknown",
            },
        }
    }
}

pub(crate) fn validate_audited_layout(profile: &SdkProfile, layout: &str) -> Result<(), String> {
    if profile.boot_profile_id == 0
        || profile.compatible_boot_profiles.contains(&profile.boot_profile_id)
    {
        return Err("Invalid boot_profile_id in firmware layout profile".into());
    }
    let geometry = (
        profile.iap_partition_size,
        profile.runtime_address,
        profile.runtime_partition_size,
        profile.runtime_region_size,
        profile.app_region_offset,
        profile.app_region_size,
    );
    let expected = match layout {
        "legacy" => (0x30000, 0x60000, 0x3a0000, 0x180000, 0x180000, 0x220000),
        "ble-v2" => (0x70000, 0x90000, 0x370000, 0x200000, 0x200000, 0x170000),
        _ => return Err(format!("Unsupported Flash layout: {layout}")),
    };
    if geometry != expected {
        return Err(format!(
            "Flash partition geometry does not match audited layout {layout}"
        ));
    }
    Ok(())
}

pub(crate) fn detect_device_layout(info: &[u8], identity: &[u8]) -> &'static str {
    if info.len() != 60 || info[0] != 1 || identity.len() != 44 {
        return "unknown";
    }
    let mode = info[1];
    let (iap_addr, iap_size, runtime_addr) = match mode {
        1 => (word(info, 4), word(info, 8), word(info, 12)),
        2 => (word(info, 12), word(info, 16), word(info, 4)),
        _ => return "unknown",
    };
    if iap_addr != 0x10000 {
        return "unknown";
    }
    let runtime_region = word(identity, 24);
    let app_offset = word(identity, 28);
    let app_region = word(identity, 32);
    match (iap_size, runtime_addr, runtime_region, app_offset, app_region) {
        (0x70000, 0x90000, 0x200000, 0x200000, 0x170000) => "ble-v2",
        (0x30000, 0x60000, 0x180000, 0x180000, 0x220000) => "legacy",
        _ => "unknown",
    }
}

#[derive(Deserialize)]
pub(crate) struct SdkJson {
    pub(crate) format_version: u32,
    pub(crate) profile: SdkProfile,
    pub(crate) ram_base: u32,
    pub(crate) runtime_sha256: String,
    #[serde(default)]
    pub(crate) firmware_directory: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct SdkJsonV2 {
    pub(crate) format_version: u32,
    pub(crate) layouts: HashMap<String, SdkJson>,
}

pub(crate) enum ParsedSdkJson {
    V1(SdkJson),
    V2(HashMap<String, SdkJson>),
}

pub(crate) fn parse_sdk_json(bytes: &[u8]) -> Result<ParsedSdkJson, &'static str> {
    #[derive(Deserialize)]
    struct VersionProbe {
        format_version: u32,
    }
    let probe: VersionProbe = serde_json::from_slice(bytes).map_err(|_| "metadata")?;
    match probe.format_version {
        1 => {
            let sdk: SdkJson = serde_json::from_slice(bytes).map_err(|_| "metadata")?;
            Ok(ParsedSdkJson::V1(sdk))
        }
        2 => {
            let sdk: SdkJsonV2 = serde_json::from_slice(bytes).map_err(|_| "metadata")?;
            if sdk.format_version != 2
                || sdk.layouts.len() != 2
                || !sdk.layouts.contains_key("legacy")
                || !sdk.layouts.contains_key("ble-v2")
            {
                return Err("metadata");
            }
            for (name, entry) in &sdk.layouts {
                let expected_dir = format!("firmware/{name}");
                if entry.firmware_directory.as_deref() != Some(expected_dir.as_str())
                    || entry.profile.resolved_layout() != name.as_str()
                    || validate_audited_layout(&entry.profile, name).is_err()
                {
                    return Err("metadata");
                }
            }
            Ok(ParsedSdkJson::V2(sdk.layouts))
        }
        _ => Err("metadata"),
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseLayoutSummary {
    pub layout: String,
    pub boot_profile_id: u32,
    pub package_bytes: u32,
}

#[derive(Clone)]
pub(crate) struct RemoteLayoutVariant {
    pub(crate) layout: &'static str,
    pub(crate) runtime_url: String,
    pub(crate) runtime_size: Option<u32>,
    pub(crate) app_url: String,
    pub(crate) release: SdkRelease,
    pub(crate) profile: SdkProfile,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SdkRelease {
    pub(crate) tag: String,
    pub(crate) name: Option<String>,
    pub(crate) published_at: Option<String>,
    pub(crate) release_url: String,
    pub(crate) runtime_version: String,
    pub(crate) runtime_sha256: String,
    pub(crate) app_version: u32,
    pub(crate) min_runtime_api: String,
    pub(crate) api_version: u32,
    pub(crate) boot_profile_id: u32,
    pub(crate) profile: u32,
    pub(crate) package_bytes: u32,
    pub(crate) package_sha256: String,
    #[serde(default)]
    pub(crate) layouts: Vec<ReleaseLayoutSummary>,
    #[serde(skip)]
    pub(crate) app_id: u32,
    #[serde(skip)]
    pub(crate) ram_base: u32,
    #[serde(skip)]
    pub(crate) sdk_profile: Option<SdkProfile>,
    #[serde(skip)]
    pub(crate) remote_variants: Vec<RemoteLayoutVariant>,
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
    layout: &'static str,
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
pub struct BleIapTarget {
    id: String,
    name: String,
    mode: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInstallResult {
    layout: String,
    runtime_version: String,
    api_version: u32,
    ram_base: u32,
    usb_path: String,
    app_preserved: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BleRuntimeInstallResult {
    layout: String,
    runtime_version: String,
    bytes: usize,
    boot_indication_received: bool,
    runtime_started: bool,
    app_valid: bool,
    app_running: bool,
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

pub(crate) fn is_sha256(digest: &str) -> bool {
    digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_lowercase_sha256(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn parse_runtime_revision(version: &str) -> Option<u32> {
    let digits = version.trim().strip_prefix('r')?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok()
}

fn check_runtime_no_downgrade(current_version: &str, target_version: &str) -> Result<(), String> {
    if let (Some(current), Some(target)) = (
        parse_runtime_revision(current_version),
        parse_runtime_revision(target_version),
    ) {
        if target < current {
            return Err(format!(
                "Installed Runtime {current_version}; refusing downgrade to {target_version}"
            ));
        }
    }
    Ok(())
}

pub(crate) fn sha256_matches(bytes: &[u8], expected_hex: &str) -> bool {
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

pub(crate) fn validate_sdk_metadata(
    runtime: &RuntimeMetadata,
    app: &AppMetadata,
    sdk: &SdkJson,
) -> Result<(), &'static str> {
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
        || parse_hex(&app.manifest.app_id).is_none()
        || parse_hex(&app.manifest.min_runtime_api).is_none()
    {
        return Err("metadata");
    }
    Ok(())
}

fn is_safe_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 64
        && tag != "."
        && tag != ".."
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

async fn fetch_remote_layout_variant(
    client: &Client,
    repository: &Repository,
    tag: &str,
    release_name: Option<String>,
    published_at: Option<String>,
    firmware_dir: String,
    sdk: SdkJson,
) -> Result<RemoteLayoutVariant, &'static str> {
    let root = format!("{}/{tag}/{firmware_dir}", repository.files);
    let runtime_url = format!("{root}/runtime-build.json");
    let app_url = format!("{root}/app-package.json");
    let (runtime, app): (RuntimeMetadata, AppMetadata) =
        tokio::try_join!(get_json(client, &runtime_url), get_json(client, &app_url))?;
    validate_sdk_metadata(&runtime, &app, &sdk)?;
    let app_id = parse_hex(&app.manifest.app_id).ok_or("metadata")?;
    let layout = sdk.profile.resolved_layout();
    let api_version = sdk.profile.api_version;
    let boot_profile_id = sdk.profile.boot_profile_id;
    let profile = sdk.profile;
    let rel = SdkRelease {
        release_url: format!("{}/{tag}", repository.tags),
        tag: tag.to_string(),
        name: release_name,
        published_at,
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
            layout: layout.to_string(),
            boot_profile_id,
            package_bytes: app.size,
        }],
        app_id,
        ram_base: app.ram_base,
        sdk_profile: Some(profile.clone()),
        remote_variants: Vec::new(),
    };
    let runtime_url = format!("{root}/tinyspec_runtime.bin");
    let app_url = format!("{root}/hello.xapp");
    Ok(RemoteLayoutVariant {
        layout,
        runtime_url,
        runtime_size: None,
        app_url,
        release: rel,
        profile,
    })
}

fn deserialize_u32_or_hex<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum IntOrHex {
        Int(u32),
        Hex(String),
    }
    match IntOrHex::deserialize(deserializer)? {
        IntOrHex::Int(value) => Ok(value),
        IntOrHex::Hex(text) => parse_hex(text.trim())
            .ok_or_else(|| serde::de::Error::custom("expected u32 integer or 0x hex string")),
    }
}

#[derive(Deserialize)]
struct CosFirmwareIndex {
    schema: String,
    product: String,
    target: String,
    channel: String,
    latest: Option<String>,
    releases: Vec<CosReleaseRecord>,
}

#[derive(Deserialize)]
struct CosReleaseRecord {
    id: String,
    sdk_version: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    notes: Option<LocalizedText>,
    #[serde(default)]
    variants: Vec<CosVariant>,
}

#[derive(Deserialize)]
struct CosVariant {
    layout: String,
    profile: SdkProfile,
    profile_id: u32,
    boot_profile_id: u32,
    ram_base: u32,
    runtime_version: String,
    #[serde(deserialize_with = "deserialize_u32_or_hex")]
    app_id: u32,
    app_version: u32,
    #[serde(deserialize_with = "deserialize_u32_or_hex")]
    min_runtime_api: u32,
    runtime: CosRuntimeDownload,
    app: CosAppDownload,
}

#[derive(Deserialize)]
struct CosRuntimeDownload {
    url: String,
    size: u32,
    sha256: String,
}

#[derive(Deserialize)]
struct CosAppDownload {
    url: String,
    size: u32,
    sha256: String,
    runtime_sha256: String,
}

fn is_valid_cos_download_url(raw: &str, expected_ext: &str) -> bool {
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    url.scheme() == "https"
        && url.host_str() == Some(COS_HOST)
        && url.path().ends_with(expected_ext)
}

fn parse_cos_firmware_index(bytes: &[u8]) -> Result<SdkRelease, &'static str> {
    let index: CosFirmwareIndex = serde_json::from_slice(bytes).map_err(|_| "metadata")?;
    if index.schema != COS_INDEX_SCHEMA
        || index.product != "tinySpec"
        || index.target != "tinyspec-c3"
        || index.channel != "stable"
    {
        return Err("metadata");
    }
    let Some(latest_id) = index.latest.as_deref() else {
        return Err("noUpdates");
    };
    let record = index
        .releases
        .into_iter()
        .find(|entry| entry.id == latest_id)
        .ok_or("metadata")?;
    if !is_safe_tag(&record.id) || !is_safe_tag(&record.sdk_version) || record.variants.is_empty() {
        return Err("metadata");
    }

    let mut seen_layouts = Vec::new();
    let mut remote_variants = Vec::new();
    for variant in record.variants {
        let layout: &'static str = match variant.layout.as_str() {
            "legacy" => "legacy",
            "ble-v2" => "ble-v2",
            _ => continue,
        };
        if seen_layouts.contains(&layout) {
            return Err("metadata");
        }
        if variant.profile.resolved_layout() != layout
            || validate_audited_layout(&variant.profile, layout).is_err()
            || variant.profile_id != variant.profile.profile_id
            || variant.boot_profile_id != variant.profile.boot_profile_id
            || parse_runtime_revision(&variant.runtime_version).is_none()
            || variant.app_id == 0
            || variant.min_runtime_api == 0
            || !is_valid_cos_download_url(&variant.runtime.url, ".bin")
            || variant.runtime.size < 24
            || variant.runtime.size > variant.profile.runtime_region_size
            || (variant.runtime.size as usize) > MAX_RUNTIME_BYTES
            || !is_lowercase_sha256(&variant.runtime.sha256)
            || !is_valid_cos_download_url(&variant.app.url, ".xapp")
            || !(76..=MAX_APP_BYTES as u32).contains(&variant.app.size)
            || !is_lowercase_sha256(&variant.app.sha256)
            || variant.app.runtime_sha256 != variant.runtime.sha256
        {
            return Err("metadata");
        }
        seen_layouts.push(layout);
        let min_runtime_api = format!("0x{:08x}", variant.min_runtime_api);
        let api_version = variant.profile.api_version;
        let rel = SdkRelease {
            tag: record.id.clone(),
            name: record.notes.as_ref().and_then(LocalizedText::preferred_text),
            published_at: record.published_at.clone(),
            release_url: COS_INDEX_URL.to_string(),
            runtime_version: variant.runtime_version,
            runtime_sha256: variant.runtime.sha256,
            app_version: variant.app_version,
            min_runtime_api,
            api_version,
            boot_profile_id: variant.boot_profile_id,
            profile: variant.profile_id,
            package_bytes: variant.app.size,
            package_sha256: variant.app.sha256,
            layouts: vec![ReleaseLayoutSummary {
                layout: layout.to_string(),
                boot_profile_id: variant.boot_profile_id,
                package_bytes: variant.app.size,
            }],
            app_id: variant.app_id,
            ram_base: variant.ram_base,
            sdk_profile: Some(variant.profile.clone()),
            remote_variants: Vec::new(),
        };
        remote_variants.push(RemoteLayoutVariant {
            layout,
            runtime_url: variant.runtime.url,
            runtime_size: Some(variant.runtime.size),
            app_url: variant.app.url,
            release: rel,
            profile: variant.profile,
        });
    }

    if remote_variants.is_empty() {
        return Err("metadata");
    }

    // Keep legacy first when both layouts are present for consistent display ordering.
    remote_variants.sort_by_key(|v| if v.layout == "legacy" { 0u8 } else { 1u8 });

    let first_rt = &remote_variants[0].release.runtime_version;
    let first_app = remote_variants[0].release.app_version;
    let first_api = remote_variants[0].release.api_version;
    if remote_variants.iter().any(|v| {
        &v.release.runtime_version != first_rt
            || v.release.app_version != first_app
            || v.release.api_version != first_api
    }) {
        return Err("metadata");
    }

    let summaries = remote_variants
        .iter()
        .map(|v| ReleaseLayoutSummary {
            layout: v.layout.to_string(),
            boot_profile_id: v.release.boot_profile_id,
            package_bytes: v.release.package_bytes,
        })
        .collect();
    let mut primary = remote_variants[0].release.clone();
    primary.layouts = summaries;
    primary.remote_variants = remote_variants;
    Ok(primary)
}

async fn lookup_cos(client: &Client) -> Result<SdkRelease, &'static str> {
    let bytes = metadata_bytes(client, COS_INDEX_URL).await?;
    parse_cos_firmware_index(&bytes)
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
    if release.draft || release.prerelease || !is_safe_tag(&tag) {
        return Err("metadata");
    }
    let sdk_url = format!("{}/{tag}/sdk.json", repository.files);
    let sdk_bytes = metadata_bytes(client, &sdk_url).await?;
    match parse_sdk_json(&sdk_bytes)? {
        ParsedSdkJson::V1(sdk) => {
            let variant = fetch_remote_layout_variant(
                client,
                repository,
                &tag,
                release.name,
                release.published_at,
                "firmware".into(),
                sdk,
            )
            .await?;
            let mut primary = variant.release.clone();
            primary.remote_variants = vec![variant];
            Ok(primary)
        }
        ParsedSdkJson::V2(mut layouts) => {
            let legacy_sdk = layouts.remove("legacy").ok_or("metadata")?;
            let ble_v2_sdk = layouts.remove("ble-v2").ok_or("metadata")?;
            let (legacy_var, ble_v2_var) = tokio::try_join!(
                fetch_remote_layout_variant(
                    client,
                    repository,
                    &tag,
                    release.name.clone(),
                    release.published_at.clone(),
                    "firmware/legacy".into(),
                    legacy_sdk,
                ),
                fetch_remote_layout_variant(
                    client,
                    repository,
                    &tag,
                    release.name,
                    release.published_at,
                    "firmware/ble-v2".into(),
                    ble_v2_sdk,
                ),
            )?;
            if legacy_var.release.runtime_version != ble_v2_var.release.runtime_version
                || legacy_var.release.app_version != ble_v2_var.release.app_version
                || legacy_var.release.api_version != ble_v2_var.release.api_version
            {
                return Err("metadata");
            }
            let summaries = vec![
                ReleaseLayoutSummary {
                    layout: "legacy".into(),
                    boot_profile_id: legacy_var.release.boot_profile_id,
                    package_bytes: legacy_var.release.package_bytes,
                },
                ReleaseLayoutSummary {
                    layout: "ble-v2".into(),
                    boot_profile_id: ble_v2_var.release.boot_profile_id,
                    package_bytes: ble_v2_var.release.package_bytes,
                },
            ];
            let mut primary = legacy_var.release.clone();
            primary.layouts = summaries;
            primary.remote_variants = vec![legacy_var, ble_v2_var];
            Ok(primary)
        }
    }
}

fn allowed_url(url: &Url) -> bool {
    url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some(
                COS_HOST
                    | "api.github.com"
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

async fn cos_status(client: &Client) -> RepositoryStatus {
    match lookup_cos(client).await {
        Ok(release) => RepositoryStatus {
            name: COS_SOURCE,
            release: Some(release),
            error: None,
        },
        Err(error) => RepositoryStatus {
            name: COS_SOURCE,
            release: None,
            error: Some(error),
        },
    }
}

#[tauri::command]
pub async fn check_cos_release() -> Result<RepositoryStatus, String> {
    let client = repository_client()?;
    Ok(cos_status(&client).await)
}

#[tauri::command]
pub async fn check_sdk_releases() -> Result<[RepositoryStatus; 3], String> {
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
    let (cos, github, gitee) = tokio::join!(
        cos_status(&client),
        status(&client, &REPOSITORIES[0]),
        status(&client, &REPOSITORIES[1])
    );
    Ok([cos, gitee, github])
}

fn open_external_url(url: &str) -> Result<(), String> {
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

#[tauri::command]
pub fn open_sdk_releases(source: &str) -> Result<(), String> {
    if source == COS_SOURCE {
        return open_external_url(COS_INDEX_URL);
    }
    let url = REPOSITORIES
        .iter()
        .find(|repository| repository.name == source)
        .and_then(|repository| repository.tags.strip_suffix("/tag"))
        .ok_or_else(|| "Unknown SDK release source".to_string())?;
    open_external_url(url)
}

#[tauri::command]
pub fn open_sdk_archive_download(source: String, tag: Option<String>) -> Result<(), String> {
    let repository = REPOSITORIES
        .iter()
        .find(|entry| entry.name == source)
        .ok_or_else(|| "Unknown SDK release source".to_string())?;
    let clean_tag = match tag.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) if is_safe_tag(t) => Some(t),
        Some(_) => return Err("Invalid SDK release tag".to_string()),
        None => None,
    };
    let url = match (repository.name, clean_tag) {
        ("GitHub", Some(tag)) => {
            format!("https://github.com/OrvynAI/tinySpec/archive/refs/tags/{tag}.zip")
        }
        ("GitHub", None) => "https://github.com/OrvynAI/tinySpec/releases/latest".to_string(),
        ("Gitee", Some(tag)) => format!("https://gitee.com/orvyn/tinySpec/releases/tag/{tag}"),
        ("Gitee", None) => "https://gitee.com/orvyn/tinySpec/releases".to_string(),
        _ => return Err("Unknown SDK release source".to_string()),
    };
    open_external_url(&url)
}

#[tauri::command]
pub async fn import_local_sdk_package(
    request: tauri::ipc::Request<'_>,
    local_store: State<'_, LocalSdkStore>,
) -> Result<LocalSdkPackageInfo, String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected raw binary archive payload".into());
    };
    let file_name = request
        .headers()
        .get("x-file-name")
        .and_then(|value| value.to_str().ok())
        .map(percent_decode_header)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "sdk-release-package".into());
    let payload = bytes.clone();
    let loaded = tokio::task::spawn_blocking(move || {
        parse_and_verify_local_package(file_name, &payload)
    })
    .await
    .map_err(|error| error.to_string())??;
    let info = loaded.info.clone();
    let mut guard = local_store.lock().await;
    *guard = Some(loaded);
    Ok(info)
}

#[tauri::command]
pub async fn import_local_sdk_paths(
    paths: Vec<String>,
    local_store: State<'_, LocalSdkStore>,
) -> Result<LocalSdkPackageInfo, String> {
    let loaded = tokio::task::spawn_blocking(move || parse_and_verify_local_paths(paths))
        .await
        .map_err(|error| error.to_string())??;
    let info = loaded.info.clone();
    let mut guard = local_store.lock().await;
    *guard = Some(loaded);
    Ok(info)
}

#[tauri::command]
pub async fn get_local_sdk_package(
    local_store: State<'_, LocalSdkStore>,
) -> Result<Option<LocalSdkPackageInfo>, String> {
    let guard = local_store.lock().await;
    Ok(guard.as_ref().map(|loaded| loaded.info.clone()))
}

#[tauri::command]
pub async fn clear_local_sdk_package(
    local_store: State<'_, LocalSdkStore>,
) -> Result<(), String> {
    let mut guard = local_store.lock().await;
    *guard = None;
    Ok(())
}

pub(crate) fn parse_hex(value: &str) -> Option<u32> {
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

async fn read_target_wifi<'a>(
    wifi: &Client,
    ip: Ipv4Addr,
    resolved: &'a ResolvedReleaseSource,
) -> Result<(Target, SelectedRelease<'a>), String> {
    use crate::queries::wifi_query;
    let info = wifi_query(wifi, ip, RuntimeQuery::RuntimeInfo, None).await?;
    let identity = wifi_query(wifi, ip, RuntimeQuery::Identity, None).await?;
    let app = wifi_query(wifi, ip, RuntimeQuery::AppInfo, None).await?;
    let selected = resolved.select_for_device(&info, &identity)?;
    let caps = validate_target(&info, &identity, &app, &selected.release, false)?;
    let description = wifi_query(wifi, ip, RuntimeQuery::Description, None).await?;
    let serial = validate_description(&description, 2)?;
    Ok((Target { serial, caps }, selected))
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
        if release.app_version < current {
            return Err(format!(
                "Installed App v{current}; refusing downgrade to SDK App v{}",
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

pub(crate) fn validate_runtime_image(data: &[u8], runtime_region_size: u32) -> Result<(), String> {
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
pub(crate) struct UsbBootIdentity {
    mode: u32,
    maintenance: u32,
    boot_profile: u32,
    api_version: u32,
    ram_base: u32,
    version: String,
}

pub(crate) fn validate_usb_boot_contract(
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

pub(crate) fn validate_app_package_header(
    package: &[u8],
    release: &SdkRelease,
    caps: Option<u32>,
) -> Result<(), String> {
    let expected = release.package_bytes as usize;
    if !(76..=MAX_APP_BYTES).contains(&expected) {
        return Err("Unexpected SDK package size".into());
    }
    if package.len() != expected
        || !sha256_matches(package, &release.package_sha256)
        || package[..8] != [b'X', b'A', b'N', b'3', 3, 0, 76, 0]
        || word(package, 8) != 2
        || Some(word(package, 12)) != parse_hex(&release.min_runtime_api)
        || caps.is_some_and(|supported| word(package, 16) & !supported != 0)
        || word(package, 20) != release.package_bytes
        || word(package, 56) != release.ram_base
        || word(package, 68) != release.app_id
        || word(package, 72) != release.app_version
    {
        return Err("SDK package checksum or header does not match the verified manifest".into());
    }
    Ok(())
}

async fn download_package(
    client: &Client,
    url: &str,
    release: &SdkRelease,
    caps: u32,
) -> Result<Vec<u8>, String> {
    let parsed = Url::parse(url).map_err(|_| "Invalid SDK package URL".to_string())?;
    if !allowed_url(&parsed) {
        return Err("Refusing to download SDK package from untrusted host".into());
    }
    let expected = release.package_bytes as usize;
    if !(76..=MAX_APP_BYTES).contains(&expected) {
        return Err("Unexpected SDK package size".into());
    }
    let mut response = client
        .get(parsed)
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
    validate_app_package_header(&package, release, Some(caps))?;
    Ok(package)
}

async fn download_runtime_binary(
    client: &Client,
    url: &str,
    expected_size: Option<u32>,
    release: &SdkRelease,
    profile: &SdkProfile,
) -> Result<Vec<u8>, String> {
    let parsed = Url::parse(url).map_err(|_| "Invalid Runtime binary URL".to_string())?;
    if !allowed_url(&parsed) {
        return Err("Refusing to download Runtime binary from untrusted host".into());
    }
    let max_bytes = (profile.runtime_region_size as usize).min(MAX_RUNTIME_BYTES);
    let limit = match expected_size {
        Some(size) if (size as usize) <= max_bytes => size as usize,
        Some(_) => return Err("Runtime binary exceeds the device Runtime Flash region".into()),
        None => max_bytes,
    };
    let mut response = client
        .get(parsed)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?;
    let mut binary = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if chunk.len() > limit.saturating_sub(binary.len()) {
            return Err("Runtime binary exceeds the manifest or Runtime Flash region".into());
        }
        binary.extend_from_slice(&chunk);
    }
    if let Some(size) = expected_size {
        if binary.len() != size as usize {
            return Err("Runtime binary size does not match the verified manifest".into());
        }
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

pub(crate) fn check_iap_protection_payload(
    data: &[u8],
    layout: &str,
    require_v2: bool,
) -> Result<(), String> {
    if !matches!(data.len(), 16 | 20) {
        return Err(format!(
            "Failed to query IAP Flash protection (unexpected len {})",
            data.len()
        ));
    }
    let version = word(data, 0);
    let ready = word(data, 4);
    let status_reg = word(data, 8);
    let error_code = word(data, 12);

    if require_v2 && (version != 2 || data.len() != 20) {
        return Err("Missing v2 IAP Flash protection status".into());
    }

    if version == 2 && data.len() == 20 {
        let pending = word(data, 16);
        if error_code != 0 || ready > 1 || pending > 1 || ready + pending != 1 {
            return Err(format!(
                "IAP Flash protection failed (error={error_code}, ready={ready}, pending={pending}, SR=0x{status_reg:04x}); IAP blocks Runtime installation."
            ));
        }
        if ready == 1 {
            let expected_bp = match layout {
                "ble-v2" => Some(0x30u32),
                "legacy" => Some(0x2cu32),
                _ => None,
            };
            if let Some(bp) = expected_bp {
                if (status_reg & 0xfc) != bp || (status_reg & 0x4100) != 0x100 {
                    return Err(format!(
                        "Incorrect {layout} IAP Flash protection status (SR=0x{status_reg:04x}, expected BP=0x{bp:02x} with SRP1=1)."
                    ));
                }
            }
        } else if (status_reg & 0x41fc) != 0 {
            return Err(format!(
                "Unexpected Flash protection bits in calibration-pending state (SR=0x{status_reg:04x})."
            ));
        }
        return Ok(());
    }

    if ready == 0 || error_code != 0 {
        return Err(format!(
            "IAP Flash protection failed (error={error_code}, SR=0x{status_reg:04x}); IAP blocks Runtime installation."
        ));
    }
    Ok(())
}

async fn check_iap_protection(link: &mut UsbLink, layout: &str) -> Result<(), String> {
    let reply = link
        .exchange(0x18, &[], Duration::from_secs(3))
        .await
        .map_err(|error| error.to_string())?;
    if reply.status == 5 {
        if layout == "ble-v2" {
            return Err("New-layout IAP must report Flash protection status (0x18)".into());
        }
        // Older legacy IAP without 0x18 protection query.
        return Ok(());
    }
    if reply.status != 0 {
        return Err(format!(
            "Failed to query IAP Flash protection (status {}, len {})",
            reply.status,
            reply.data.len()
        ));
    }
    check_iap_protection_payload(&reply.data, layout, layout == "ble-v2")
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
            let detected_layout = match (info.as_deref(), identity.as_deref()) {
                (Some(i), Some(id)) => detect_device_layout(i, id),
                _ => "unknown",
            };
            targets.push(UsbUpdateTarget {
                path: port.path,
                usb_serial: port.serial_number,
                device_serial: desc
                    .as_deref()
                    .and_then(|d| validate_description(d, 2).ok())
                    .and_then(|s| String::from_utf8(s.to_vec()).ok()),
                mode: "runtime",
                layout: detected_layout,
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

        let detected_layout = identity
            .as_deref()
            .map(|id| detect_device_layout(&info_reply.data, id))
            .unwrap_or("unknown");

        targets.push(UsbUpdateTarget {
            path: port.path,
            usb_serial: port.serial_number,
            device_serial,
            mode: mode_str,
            layout: detected_layout,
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

struct SelectedRelease<'a> {
    source: &'a ResolvedReleaseSource,
    layout: &'static str,
    runtime_url: Option<String>,
    runtime_size: Option<u32>,
    app_url: Option<String>,
    release: SdkRelease,
    profile: SdkProfile,
    local_runtime: Option<&'a [u8]>,
    local_app: Option<&'a [u8]>,
}

impl SelectedRelease<'_> {
    async fn load_runtime(&self) -> Result<Vec<u8>, String> {
        match self.source {
            ResolvedReleaseSource::Remote { client, .. } => {
                let url = self
                    .runtime_url
                    .as_deref()
                    .ok_or_else(|| "Missing Runtime download URL".to_string())?;
                download_runtime_binary(
                    client,
                    url,
                    self.runtime_size,
                    &self.release,
                    &self.profile,
                )
                .await
            }
            ResolvedReleaseSource::Local(_) => {
                let binary = self.local_runtime.ok_or_else(|| {
                    "The loaded local package does not contain a Runtime binary for this layout"
                        .to_string()
                })?;
                if !sha256_matches(binary, &self.release.runtime_sha256) {
                    return Err("Local Runtime binary SHA-256 verification failed".into());
                }
                validate_runtime_image(binary, self.profile.runtime_region_size)?;
                Ok(binary.to_vec())
            }
        }
    }

    async fn load_app(&self, caps: u32) -> Result<Vec<u8>, String> {
        match self.source {
            ResolvedReleaseSource::Remote { client, .. } => {
                let url = self
                    .app_url
                    .as_deref()
                    .ok_or_else(|| "Missing App download URL".to_string())?;
                download_package(client, url, &self.release, caps).await
            }
            ResolvedReleaseSource::Local(_) => {
                let package = self.local_app.ok_or_else(|| {
                    "The loaded local package does not contain an App binary for this layout"
                        .to_string()
                })?;
                validate_app_package_header(package, &self.release, Some(caps))?;
                Ok(package.to_vec())
            }
        }
    }
}

enum ResolvedReleaseSource {
    Remote {
        client: Client,
        release: SdkRelease,
    },
    Local(LoadedLocalPackage),
}

impl ResolvedReleaseSource {
    fn is_local(&self) -> bool {
        matches!(self, Self::Local(_))
    }

    fn matches_runtime_request(&self, sdk_tag: &str, runtime_sha256: &str) -> bool {
        match self {
            Self::Remote { release, .. } => {
                release.tag == sdk_tag
                    && (release.runtime_sha256 == runtime_sha256
                        || release
                            .remote_variants
                            .iter()
                            .any(|v| v.release.runtime_sha256 == runtime_sha256))
            }
            Self::Local(local) => {
                local.info.release.tag == sdk_tag && local.has_runtime_sha256(runtime_sha256)
            }
        }
    }

    fn matches_app_request(&self, sdk_tag: &str, package_sha256: &str) -> bool {
        match self {
            Self::Remote { release, .. } => {
                release.tag == sdk_tag
                    && (release.package_sha256 == package_sha256
                        || release
                            .remote_variants
                            .iter()
                            .any(|v| v.release.package_sha256 == package_sha256))
            }
            Self::Local(local) => {
                local.info.release.tag == sdk_tag && local.has_package_sha256(package_sha256)
            }
        }
    }

    fn single_variant_fallback(&self) -> Result<SelectedRelease<'_>, String> {
        match self {
            Self::Remote { release, .. } => {
                if release.remote_variants.len() > 1 {
                    return Err(
                        "Cannot auto-select a layout from a dual-layout SDK release without device identity"
                            .into(),
                    );
                }
                if let Some(variant) = release.remote_variants.first() {
                    return Ok(SelectedRelease {
                        source: self,
                        layout: variant.layout,
                        runtime_url: Some(variant.runtime_url.clone()),
                        runtime_size: variant.runtime_size,
                        app_url: Some(variant.app_url.clone()),
                        release: variant.release.clone(),
                        profile: variant.profile.clone(),
                        local_runtime: None,
                        local_app: None,
                    });
                }
                Err("Missing remote firmware download variant".into())
            }
            Self::Local(local) => {
                if local.variants.len() != 1 {
                    return Err(
                        "Cannot auto-select a layout from a multi-layout package without device identity"
                            .into(),
                    );
                }
                let variant = &local.variants[0];
                let profile = variant
                    .info
                    .release
                    .sdk_profile
                    .clone()
                    .ok_or_else(|| "Missing SDK profile metadata".to_string())?;
                Ok(SelectedRelease {
                    source: self,
                    layout: profile.resolved_layout(),
                    runtime_url: None,
                    runtime_size: None,
                    app_url: None,
                    release: variant.info.release.clone(),
                    profile,
                    local_runtime: variant.runtime_binary.as_deref(),
                    local_app: variant.app_binary.as_deref(),
                })
            }
        }
    }

    fn select_for_device(
        &self,
        info: &[u8],
        identity: &[u8],
    ) -> Result<SelectedRelease<'_>, String> {
        match self {
            Self::Remote { release, .. } => {
                if !release.remote_variants.is_empty() {
                    let mut matched = Vec::new();
                    let mut last_error = None;
                    for variant in &release.remote_variants {
                        match validate_usb_boot_contract(info, identity, &variant.profile) {
                            Ok(_) => matched.push(variant),
                            Err(error) => last_error = Some(error),
                        }
                    }
                    if matched.len() == 1 {
                        let variant = matched[0];
                        return Ok(SelectedRelease {
                            source: self,
                            layout: variant.layout,
                            runtime_url: Some(variant.runtime_url.clone()),
                            runtime_size: variant.runtime_size,
                            app_url: Some(variant.app_url.clone()),
                            release: variant.release.clone(),
                            profile: variant.profile.clone(),
                            local_runtime: None,
                            local_app: None,
                        });
                    }
                    if matched.len() > 1 {
                        return Err(
                            "SDK release matched multiple layouts for this device; refusing to erase or write."
                                .into(),
                        );
                    }
                    if release.remote_variants.len() > 1 {
                        return Err(
                            "No exact matching Flash layout was found in this SDK release for the connected device; no erase allowed."
                                .into(),
                        );
                    }
                    return Err(last_error.unwrap_or_else(|| {
                        "Device boot_profile_id or Flash layout is incompatible with this SDK release."
                            .into()
                    }));
                }
                Err("Missing remote firmware download variants".into())
            }
            Self::Local(local) => {
                let variant = local.select_for_device(info, identity)?;
                let profile = variant
                    .info
                    .release
                    .sdk_profile
                    .clone()
                    .ok_or_else(|| "Missing SDK profile metadata".to_string())?;
                Ok(SelectedRelease {
                    source: self,
                    layout: profile.resolved_layout(),
                    runtime_url: None,
                    runtime_size: None,
                    app_url: None,
                    release: variant.info.release.clone(),
                    profile,
                    local_runtime: variant.runtime_binary.as_deref(),
                    local_app: variant.app_binary.as_deref(),
                })
            }
        }
    }
}

async fn resolve_release_source(
    source: &str,
    local_store: &State<'_, LocalSdkStore>,
) -> Result<ResolvedReleaseSource, String> {
    if source == LOCAL_SOURCE {
        let guard = local_store.lock().await;
        let local = guard
            .clone()
            .ok_or_else(|| "No local SDK release package is loaded. Upload one first.".to_string())?;
        return Ok(ResolvedReleaseSource::Local(local));
    }
    if source == COS_SOURCE {
        let client = repository_client()?;
        let release = lookup_cos(&client)
            .await
            .map_err(|error| format!("COS firmware lookup failed ({error})"))?;
        return Ok(ResolvedReleaseSource::Remote { client, release });
    }
    let repository = REPOSITORIES
        .iter()
        .find(|entry| entry.name == source)
        .ok_or_else(|| "Unknown SDK repository".to_string())?;
    let client = repository_client()?;
    let release = lookup(&client, repository)
        .await
        .map_err(|error| format!("SDK lookup failed ({error})"))?;
    Ok(ResolvedReleaseSource::Remote { client, release })
}

#[tauri::command]
pub async fn install_sdk_runtime_usb(
    app: AppHandle,
    source: String,
    sdk_tag: String,
    runtime_sha256: String,
    usb_path: String,
    state: State<'_, MeasurementState>,
    local_store: State<'_, LocalSdkStore>,
    lock: State<'_, UpgradeLock>,
) -> Result<RuntimeInstallResult, String> {
    let _guard = lock
        .try_lock()
        .map_err(|_| "An upgrade is already in progress".to_string())?;
    emit_progress(&app, "USB", "runtime", "verifying", 0, 0);
    let resolved = resolve_release_source(&source, &local_store).await?;
    if !resolved.matches_runtime_request(&sdk_tag, &runtime_sha256) {
        return Err("The SDK release changed. Check releases again before installing.".into());
    }

    // Release active measurement session if it holds the USB port.
    {
        let mut guard = state.lock().await;
        if guard.is_connected() {
            guard
                .disconnect_and_notify(&app, "released", "Released session for firmware update".into())
                .await;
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

    let mut link = open_usb_blocking(usb_path.clone()).await?;
    let info = usb_request(&mut link, 0x01, &[], Duration::from_secs(3)).await?;
    let identity = usb_request(&mut link, 0x02, &[], Duration::from_secs(3)).await?;
    let selected = resolved.select_for_device(&info, &identity)?;
    let release = selected.release.clone();
    let profile = selected.profile.clone();
    let layout = selected.layout;
    let boot_id = validate_usb_boot_contract(&info, &identity, &profile)?;
    if boot_id.mode == 2 {
        check_runtime_no_downgrade(&boot_id.version, &release.runtime_version)?;
    }
    let initial_serial = link
        .exchange(0x04, &[], Duration::from_secs(3))
        .await
        .ok()
        .filter(|r| r.status == 0)
        .and_then(|r| validate_description(&r.data, boot_id.mode).ok());

    if !resolved.is_local() {
        emit_progress(&app, "USB", "runtime", "downloading", 0, 0);
    }
    let binary = selected.load_runtime().await?;
    let total_bytes = binary.len();

    emit_progress(&app, "USB", "runtime", "enteringIap", 0, total_bytes);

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

    check_iap_protection(&mut link, layout).await?;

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
        layout: layout.to_string(),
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
    local_store: State<'_, LocalSdkStore>,
    lock: State<'_, UpgradeLock>,
) -> Result<u32, String> {
    let _guard = lock
        .try_lock()
        .map_err(|_| "An upgrade is already in progress".to_string())?;
    emit_progress(&app, "USB", "app", "verifying", 0, 0);
    let resolved = resolve_release_source(&source, &local_store).await?;
    if !resolved.matches_app_request(&sdk_tag, &package_sha256) {
        return Err("The SDK release changed. Check releases again before installing.".into());
    }

    // Release active measurement session if it holds the USB port.
    {
        let mut guard = state.lock().await;
        if guard.is_connected() {
            guard
                .disconnect_and_notify(&app, "released", "Released session for firmware update".into())
                .await;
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
    let selected = resolved.select_for_device(&info, &identity)?;
    let release = selected.release.clone();
    let caps = validate_target(&info, &identity, &app_info, &release, true)?;
    let desc = usb_request(&mut link, 0x04, &[], Duration::from_secs(3)).await?;
    let serial = validate_description(&desc, 2)?;

    if !resolved.is_local() {
        emit_progress(&app, "USB", "app", "downloading", 0, release.package_bytes as usize);
    }
    let package = selected.load_app(caps).await?;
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
    local_store: State<'_, LocalSdkStore>,
    lock: State<'_, UpgradeLock>,
) -> Result<u32, String> {
    let _guard = lock
        .try_lock()
        .map_err(|_| "An upgrade is already in progress".to_string())?;
    emit_progress(&app, "Wi-Fi", "app", "verifying", 0, 0);
    let resolved = resolve_release_source(&source, &local_store).await?;
    if !resolved.matches_app_request(&sdk_tag, &package_sha256) {
        return Err("The SDK release changed. Check releases again before installing.".into());
    }
    let (target, selected) = read_target_wifi(&wifi, wifi_ip, &resolved).await?;
    let release = selected.release.clone();
    if !resolved.is_local() {
        emit_progress(&app, "Wi-Fi", "app", "downloading", 0, release.package_bytes as usize);
    }
    let package = selected.load_app(target.caps).await?;
    if !resolved.is_local() {
        let (target_after, _) = read_target_wifi(&wifi, wifi_ip, &resolved).await?;
        if target_after != target {
            return Err("The connected instrument changed during download".into());
        }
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
        self.transfer_with_progress(package, |stage, sent, total| emit_progress(app, "BLE", "app", stage, sent, total)).await
    }

    async fn transfer_with_progress(&mut self, package: &[u8], mut progress: impl FnMut(&'static str, usize, usize)) -> Result<(), String> {
        let total = package.len();
        let mut begin = Vec::with_capacity(8);
        begin.extend_from_slice(&(total as u32).to_le_bytes());
        begin.extend_from_slice(&crc32fast::hash(package).to_le_bytes());
        // Command 3 waits up to 10s for the running App to cooperatively exit.
        self.command(3, &begin, Duration::from_secs(30)).await?;
        progress("writing", 0, total);
        let mut last_emit = Instant::now();
        for (index, chunk) in package.chunks(self.link.update_block_size()).enumerate() {
            let offset = index * self.link.update_block_size();
            let mut data = Vec::with_capacity(4 + chunk.len());
            data.extend_from_slice(&(offset as u32).to_le_bytes());
            data.extend_from_slice(chunk);
            if let Err(error) = self.command(4, &data, Duration::from_secs(15)).await {
                let _ = self.command(6, &[], Duration::from_secs(5)).await;
                return Err(error);
            }
            let sent = offset + chunk.len();
            if sent == total || last_emit.elapsed() >= Duration::from_millis(120) {
                progress("writing", sent, total);
                last_emit = Instant::now();
            }
        }
        progress("committing", total, total);
        let _ = self.command(5, &[], Duration::from_secs(30)).await?;
        progress("restarting", total, total);
        self.link.wait_restart(Duration::from_secs(8)).await.map_err(|e| e.to_string())?;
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
async fn read_target_ble<'a>(
    link: &BleUpgradeLink,
    installer: &mut BleInstaller<'_>,
    resolved: &'a ResolvedReleaseSource,
) -> Result<(Option<Target>, SelectedRelease<'a>), String> {
    if link.uses_fast_updates() {
        let snapshot=ble_snapshot(link).await?;
        let info=&snapshot[..60];let identity=&snapshot[60..104];let app_info=&snapshot[164..];
        let selected=resolved.select_for_device(info,identity)?;
        let caps=validate_target(info,identity,app_info,&selected.release,true)?;
        let serial=validate_ble_snapshot(&snapshot)?;
        return Ok((Some(Target { serial,caps }),selected));
    }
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
        let selected = resolved.select_for_device(&info, &identity)?;
        let caps = validate_target(&info, &identity, &app_info, &selected.release, true)?;
        let desc =
            ble_runtime_query_checked(runtime_link.as_mut(), RuntimeQuery::Description).await?;
        let serial = validate_description(&desc, 2)?;
        return Ok((Some(Target { serial, caps }), selected));
    }
    // BLE recovery mode without the acquisition GATT characteristic: validate via update op 0 (APP_INFO).
    let selected = resolved.single_variant_fallback()?;
    let app_info = installer.command(0, &[], Duration::from_secs(5)).await?;
    if app_info.len() != 28 || app_info[3] != 1 {
        return Err("BLE recovery endpoint did not report a valid App status layout".into());
    }
    let runtime_api = word(&app_info, 20);
    if selected.release.app_id != 0x1001
        || parse_hex(&selected.release.min_runtime_api)
            .is_none_or(|api| api >> 16 != runtime_api >> 16 || api > runtime_api)
        || selected.release.package_bytes > word(&app_info, 8)
    {
        return Err("The SDK App is incompatible with this Runtime API or App capacity".into());
    }
    Ok((None, selected))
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
    local_store: State<'_, LocalSdkStore>,
    lock: State<'_, UpgradeLock>,
) -> Result<u32, String> {
    let _guard = lock
        .try_lock()
        .map_err(|_| "An upgrade is already in progress".to_string())?;
    emit_progress(&app, "BLE", "app", "verifying", 0, 0);
    let resolved = resolve_release_source(&source, &local_store).await?;
    if !resolved.matches_app_request(&sdk_tag, &package_sha256) {
        return Err("The SDK release changed. Check releases again before installing.".into());
    }

    let endpoint = ble_id
        .strip_prefix("ble-iap:")
        .or_else(|| ble_id.strip_prefix("ble:"))
        .unwrap_or(&ble_id)
        .to_string();
    let cached_scan = {
        let mut guard = state.lock().await;
        if guard.is_connected() {
            guard
                .disconnect_and_notify(&app, "released", "Released session for firmware update".into())
                .await;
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
        let (target, selected) = read_target_ble(&link, &mut installer, &resolved).await?;
        let release = selected.release.clone();
        let caps = match &target {
            Some(t) => t.caps,
            None => {
                let app_info = installer.command(0, &[], Duration::from_secs(5)).await?;
                word(&app_info, 24)
            }
        };
        if !resolved.is_local() {
            emit_progress(&app, "BLE", "app", "downloading", 0, release.package_bytes as usize);
        }
        let package = selected.load_app(caps).await?;
        if !resolved.is_local() {
            if let Some(expected) = &target {
                let (target_after, _) = read_target_ble(&link, &mut installer, &resolved).await?;
                if target_after.as_ref() != Some(expected) {
                    return Err("The connected BLE instrument changed during download".into());
                }
            }
        }
        installer.transfer(&app, &package).await?;
        Ok(release.app_version)
    }
    .await;

    let _ = link.close().await;
    result
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn ble_iap_request(
    link: &mut BleIapLink,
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
            "BLE IAP command 0x{command:02x} rejected (status {})",
            reply.status
        ));
    }
    Ok(reply.data)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[tauri::command]
pub async fn list_ble_iap_targets() -> Result<Vec<BleIapTarget>, String> {
    let (_scan, advertisements) = BleScan::discover(Duration::from_secs(5))
        .await
        .map_err(|error| error.to_string())?;
    let mut targets: Vec<BleIapTarget> = advertisements
        .into_iter()
        .filter_map(|adv| {
            let iap = adv.services.iter().any(|u| u.as_u128() == IAP_SERVICE_UUID)
                || adv.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("tinySpec-IAP"));
            let runtime = adv.services.iter().any(|u| u.as_u128() == SERVICE_UUID)
                || adv.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("tinySpec") || n.eq_ignore_ascii_case("tinySpec-update"));
            (iap || runtime).then(|| BleIapTarget {
                id: format!("{}:{}", if iap { "ble-iap" } else { "ble" }, adv.id),
                name: adv.name.unwrap_or_else(|| "tinySpec".into()),
                mode: if iap { "iap" } else { "runtime" },
            })
        })
        .collect();
    targets.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(targets)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[tauri::command]
pub async fn list_ble_iap_targets() -> Result<Vec<BleIapTarget>, String> {
    Ok(Vec::new())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[tauri::command]
pub async fn install_sdk_runtime_ble_iap(
    app: AppHandle,
    source: String,
    sdk_tag: String,
    runtime_sha256: String,
    ble_iap_id: String,
    state: State<'_, MeasurementState>,
    local_store: State<'_, LocalSdkStore>,
    lock: State<'_, UpgradeLock>,
) -> Result<BleRuntimeInstallResult, String> {
    let _guard = lock
        .try_lock()
        .map_err(|_| "An upgrade is already in progress".to_string())?;
    emit_progress(&app, "BLE-IAP", "runtime", "verifying", 0, 0);
    let resolved = resolve_release_source(&source, &local_store).await?;
    if !resolved.matches_runtime_request(&sdk_tag, &runtime_sha256) {
        return Err("The firmware release changed. Reload or check releases before installing.".into());
    }

    // Release active measurement session before opening BLE IAP recovery link.
    {
        let mut guard = state.lock().await;
        if guard.is_connected() {
            guard
                .disconnect_and_notify(&app, "released", "Released session for firmware update".into())
                .await;
            sleep(Duration::from_millis(500)).await;
        }
    }

    run_ble_runtime_update(&resolved, &ble_iap_id, |stage, sent, total| {
        emit_progress(&app, "BLE-IAP", "runtime", stage, sent, total);
    }).await
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn ble_snapshot(link: &BleUpgradeLink) -> Result<Vec<u8>, String> {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(40000);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let [lo, hi] = sequence.to_le_bytes();let packet = [1,14,lo,hi];
    let reply=link.exchange_update(&packet,Duration::from_secs(5)).await.map_err(|e|e.to_string())?;
    if reply.len()<5 || reply[..4]!=packet { return Err("Invalid Runtime snapshot response".into()); }
    let data=if matches!(reply[4],5|7) {
        // Read-only compatibility route: older firmware (or a busy snapshot)
        // may still expose identity through its established BLE v3 endpoint.
        // Mode transition itself always requires the explicit r91 ticket.
        let transport=link.value_transport().ok_or("Old Runtime has no readable acquisition endpoint")?;
        let mut runtime=tinyspec_driver::open_ble_runtime_link(Box::new(transport),Duration::from_secs(4)).await.map_err(|e|e.to_string())?;
        let mut data=Vec::new();
        for query in [RuntimeQuery::RuntimeInfo,RuntimeQuery::Identity,RuntimeQuery::Description,RuntimeQuery::AppInfo] {
            data.extend(ble_runtime_query_checked(runtime.as_mut(),query).await?);
        }
        data
    } else if reply[4]==0 { reply[5..].to_vec() }
    else { return Err(format!("Runtime snapshot rejected ({})",reply[4])); };
    validate_ble_snapshot(&data)?;Ok(data)
}

fn supports_ble_runtime_return(version: &str) -> bool {
    version.strip_prefix('r').and_then(|n|n.parse::<u32>().ok()).is_some_and(|n|n>=91)
}

fn validate_ble_snapshot(data: &[u8]) -> Result<[u8;12], String> {
    if data.len()!=192 || data[0..2]!=[1,2] || word(data,60)!=2 || word(data,64)!=2
        || word(data,72)!=2 || data[167]!=1 {
        return Err("Invalid Runtime BLE identity snapshot".into());
    }
    validate_description(&data[104..164],2)
}

fn validate_ble_started(data: &[u8], profile: &SdkProfile, release: &SdkRelease, serial: [u8;12]) -> Result<(),String> {
    if validate_ble_snapshot(data)? != serial { return Err("A different instrument returned after Runtime update".into()); }
    validate_usb_boot_contract(&data[..60], &data[60..104], profile)?;
    if cstr_ascii(&data[28..60]).as_deref()!=Some(release.runtime_version.as_str())
        || word(data,96)!=release.api_version || word(data,100)!=release.ram_base {
        return Err("The instrument returned over BLE with a different Runtime version/API/RAM".into());
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn wait_ble_iap(endpoint: &str, expected: Option<[u8;12]>) -> Result<BleIapLink,String> {
    timeout(Duration::from_secs(35), async {
        loop {
            let (scan, mut advertisements) = BleScan::discover(Duration::from_secs(2)).await.map_err(|e| e.to_string())?;
            advertisements.sort_by_key(|a| !a.id.eq_ignore_ascii_case(endpoint));
            let candidates: Vec<_> = advertisements.into_iter().filter(|a| {
                a.services.iter().any(|u|u.as_u128()==IAP_SERVICE_UUID)
                    || a.name.as_deref().is_some_and(|n|n.eq_ignore_ascii_case("tinySpec-IAP"))
            }).collect();
            for candidate in &candidates {
                if expected.is_none() && !candidate.id.eq_ignore_ascii_case(endpoint) { continue; }
                let candidate_scan=scan.clone();
                if let Ok(mut link) = candidate_scan.open_iap(&candidate.id,IAP_SERVICE_UUID,IAP_VALUE_UUID).await {
                    let desc=ble_iap_request(&mut link,4,&[],Duration::from_secs(3)).await;
                    if let Ok(desc)=desc {
                        if let Ok(serial)=validate_description(&desc,1) {
                            if expected.is_none_or(|s|s==serial) { return Ok(link); }
                        }
                    }
                    let _=link.close().await;
                }
            }
            drop(scan);
        }
    }).await.map_err(|_|"Timed out reconnecting to the same instrument in BLE IAP; no USB fallback or automatic command replay".to_string())?
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn wait_ble_runtime(endpoint:&str, serial:[u8;12]) -> Result<Vec<u8>,String> {
    timeout(Duration::from_secs(35), async {
        loop {
            let (scan,mut advertisements)=BleScan::discover(Duration::from_secs(2)).await.map_err(|e|e.to_string())?;
            advertisements.sort_by_key(|a|!a.id.eq_ignore_ascii_case(endpoint));
            for candidate in advertisements.into_iter().filter(|a|a.services.iter().any(|u|u.as_u128()==SERVICE_UUID)
                || a.name.as_deref().is_some_and(|n|n.eq_ignore_ascii_case("tinySpec") || n.eq_ignore_ascii_case("tinySpec-update"))) {
                if let Ok(mut link)=scan.clone().open_upgrade(&candidate.id,SERVICE_UUID,VALUE_UUID,UPDATE_UUID).await {
                    let snapshot=ble_snapshot(&link).await;
                    let _=link.close().await;
                    if let Ok(data)=snapshot { if validate_ble_snapshot(&data).is_ok_and(|s|s==serial) { return Ok(data); } }
                }
            }
        }
    }).await.map_err(|_|"Runtime image was verified, but the same instrument did not return with a verifiable BLE Runtime snapshot; reconnect to inspect it".to_string())?
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn run_ble_runtime_update(
    resolved: &ResolvedReleaseSource, chosen_id: &str,
    mut progress: impl FnMut(&'static str, usize, usize),
) -> Result<BleRuntimeInstallResult, String> {
    let is_iap = chosen_id.starts_with("ble-iap:");
    let endpoint = chosen_id.strip_prefix("ble-iap:").or_else(|| chosen_id.strip_prefix("ble:")).unwrap_or(chosen_id).to_string();
    let mut expected_serial = None;
    let mut prepared_binary = None;
    if !is_iap {
        let (scan, _) = BleScan::discover(Duration::from_secs(3)).await.map_err(|e| e.to_string())?;
        let mut runtime = scan.open_upgrade(&endpoint, SERVICE_UUID, VALUE_UUID, UPDATE_UUID).await.map_err(|e| e.to_string())?;
        let prepared: Result<_, String> = async {
            if !runtime.uses_fast_updates() { return Err("This Runtime cannot enter IAP over BLE; Runtime r91 or newer is required".into()); }
            let snapshot = ble_snapshot(&runtime).await.map_err(|e| format!("Runtime r91 or newer is required for BLE-only IAP entry: {e}"))?;
            let serial = validate_ble_snapshot(&snapshot)?;
            let selected = resolved.select_for_device(&snapshot[..60], &snapshot[60..104])?;
            if selected.layout != "ble-v2" { return Err("BLE-only Runtime update requires ble-v2; layouts are never migrated here".into()); }
            if !supports_ble_runtime_return(&selected.release.runtime_version) {
                return Err("BLE-only Runtime updates require a destination r91+ with BLE return verification; select a matching r91+ local package".into());
            }
            if let Some(current_version) = cstr_ascii(&snapshot[28..60]) {
                check_runtime_no_downgrade(&current_version, &selected.release.runtime_version)?;
            }
            progress("downloading", 0, 0);
            let binary = selected.load_runtime().await?; // Fully checked before changing mode.
            let checked = ble_snapshot(&runtime).await?;
            if validate_ble_snapshot(&checked)? != serial || checked[28..60] != snapshot[28..60]
                || word(&checked,96)!=word(&snapshot,96) || word(&checked,100)!=word(&snapshot,100) {
                return Err("The selected Runtime instrument changed before IAP entry".into());
            }
            validate_usb_boot_contract(&checked[..60],&checked[60..104],&selected.profile)?;
            progress("enteringIap", 0, binary.len());
            let mut installer = BleInstaller { link: &runtime, sequence: 1 };
            let ticket = installer.command(12, &[], Duration::from_secs(5)).await
                .map_err(|e|format!("This Runtime cannot prepare BLE IAP entry; r91 or newer is required: {e}"))?;
            if ticket.len()!=8 || word(&ticket,0)!=1 || word(&ticket,4)==0 { return Err("Invalid BLE IAP entry ticket".into()); }
            // One mutation only. If the confirmation response is lost, observe
            // the mode change; never retry ENTER or fall back to USB.
            if let Err(error) = installer.command(13, &ticket[4..], Duration::from_secs(5)).await {
                if error.starts_with("Instrument rejected") { return Err(error); }
            }
            runtime.wait_restart(Duration::from_secs(15)).await.map_err(|e| format!("BLE IAP entry was requested but restart was not observed; no Runtime erase started: {e}"))?;
            Ok((serial, selected.release.runtime_sha256.clone(), binary))
        }.await;
        let _ = runtime.close().await;
        let (serial, hash, binary) = prepared?;
        expected_serial = Some(serial); prepared_binary = Some((hash, binary));
    }
    let mut link = wait_ble_iap(&endpoint, expected_serial).await?;
    let result: Result<BleRuntimeInstallResult, String> = async {
        let info = ble_iap_request(&mut link, 0x01, &[], Duration::from_secs(10)).await?;
        let identity = ble_iap_request(&mut link, 0x02, &[], Duration::from_secs(10)).await?;
        if info.len() != 60 || info[0] != 1 || info[1] != 1 {
            return Err("BLE Runtime recovery requires the device to be in IAP mode".into());
        }
        let selected = resolved.select_for_device(&info, &identity)?;
        if selected.layout != "ble-v2" {
            return Err("BLE Runtime recovery requires the new ble-v2 IAP layout".into());
        }
        let description = ble_iap_request(&mut link, 0x04, &[], Duration::from_secs(10)).await?;
        let serial = validate_description(&description, 1)?;
        if expected_serial.is_some_and(|expected| expected != serial) {
            return Err("The reconnected IAP is not the selected Runtime instrument".into());
        }
        let protection = ble_iap_request(&mut link, 0x18, &[], Duration::from_secs(10)).await?;
        check_iap_protection_payload(&protection, "ble-v2", true)?;

        if !resolved.is_local() {
            progress("downloading", 0, 0);
        }
        let binary = if let Some((hash, binary)) = prepared_binary.take() {
            if hash != selected.release.runtime_sha256 {
                return Err("Runtime/IAP layout or selected payload changed before erase".into());
            }
            binary
        } else { selected.load_runtime().await? };
        let total_bytes = binary.len();
        let runtime_version = selected.release.runtime_version.clone();
        // Recheck identity after download, before invalidating/erasing Runtime.
        let description = ble_iap_request(&mut link, 0x04, &[], Duration::from_secs(10)).await?;
        if validate_description(&description, 1)? != serial {
            return Err("The selected BLE IAP instrument changed during download".into());
        }

        let crc = crc32fast::hash(&binary);
        let mut begin = Vec::with_capacity(12);
        begin.extend_from_slice(&(total_bytes as u32).to_le_bytes());
        begin.extend_from_slice(&crc.to_le_bytes());
        begin.extend_from_slice(&1u32.to_le_bytes());
        let _ = ble_iap_request(&mut link, 0x10, &begin, Duration::from_secs(35)).await?;

        let transfer_result: Result<(), String> = async {
            progress("erasing", 0, total_bytes);
            let _ = ble_iap_request(&mut link, 0x11, &[], Duration::from_secs(35)).await?;

            progress("writing", 0, total_bytes);
            let mut last_emit = Instant::now();
            for (index, chunk) in binary.chunks(USB_CHUNK_BYTES).enumerate() {
                let offset = index * USB_CHUNK_BYTES;
                let mut payload = Vec::with_capacity(4 + chunk.len());
                payload.extend_from_slice(&(offset as u32).to_le_bytes());
                payload.extend_from_slice(chunk);
                let _ = ble_iap_request(&mut link, 0x12, &payload, Duration::from_secs(35)).await?;
                let sent = offset + chunk.len();
                if sent == total_bytes || last_emit.elapsed() >= Duration::from_millis(120) {
                    progress("writing", sent, total_bytes);
                    last_emit = Instant::now();
                }
            }

            progress("committing", total_bytes, total_bytes);
            let _ = ble_iap_request(&mut link, 0x13, &[], Duration::from_secs(35)).await?;
            let _ = ble_iap_request(&mut link, 0x14, &[], Duration::from_secs(35)).await?;
            Ok(())
        }
        .await;

        if let Err(error) = transfer_result {
            let _ = link.exchange(0x17, &[], Duration::from_secs(5)).await;
            return Err(error);
        }

        progress("restarting", total_bytes, total_bytes);
        link.boot_with_indication(Duration::from_secs(35))
            .await
            .map_err(|error| error.to_string())?;

        let snapshot = wait_ble_runtime(&endpoint, serial).await?;
        validate_ble_started(&snapshot, &selected.profile, &selected.release, serial)?;
        Ok(BleRuntimeInstallResult {
            layout: selected.layout.to_string(), runtime_version, bytes: total_bytes,
            boot_indication_received: true, runtime_started: true,
            app_valid: snapshot[164] == 1, app_running: snapshot[165] == 1,
        })
    }
    .await;

    let _ = link.close().await;
    result
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[tauri::command]
pub async fn install_sdk_runtime_ble_iap(
    _app: AppHandle,
    _source: String,
    _sdk_tag: String,
    _runtime_sha256: String,
    _ble_iap_id: String,
    _state: State<'_, MeasurementState>,
    _local_store: State<'_, LocalSdkStore>,
    _lock: State<'_, UpgradeLock>,
) -> Result<BleRuntimeInstallResult, String> {
    Err("BLE IAP Runtime updates are not supported on this platform".into())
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
    _local_store: State<'_, LocalSdkStore>,
    _lock: State<'_, UpgradeLock>,
) -> Result<u32, String> {
    Err("BLE App updates are not supported on this platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn hardware_source() -> ResolvedReleaseSource {
        let path = std::env::var("TINYSPEC_TEST_FIRMWARE").expect("Select a verified local firmware bundle");
        let bytes = std::fs::read(path).unwrap();
        ResolvedReleaseSource::Local(parse_and_verify_local_package("hardware-firmware.zip".into(), &bytes).unwrap())
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    async fn hardware_verify_usb(version: &str, app_version: Option<u32>) {
        let port = std::env::var("TINYSPEC_TEST_PORT").expect("Select USB verification port");
        let serial = std::env::var("TINYSPEC_TEST_SERIAL").expect("Select target serial");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < deadline, "Runtime/App startup not confirmed");
            if let Ok(mut usb) = UsbLink::open(&port) {
                if let Ok(info) = usb.exchange(1, &[], Duration::from_secs(3)).await {
                    if info.status == 0 && info.data.len() == 60 && info.data[1] == 2 {
                        let description = usb.exchange(4, &[], Duration::from_secs(3)).await.unwrap();
                        assert_eq!(validate_description(&description.data, 2).unwrap().as_slice(), serial.as_bytes());
                        assert_eq!(cstr_ascii(&info.data[28..]).unwrap(), version);
                        if let Some(expected) = app_version {
                            let status = usb.exchange(0x40, &[], Duration::from_secs(3)).await.unwrap();
                            if status.status == 0 && status.data.len() == 28 && status.data[..3] == [1, 1, 1] {
                                assert_eq!(word(&status.data, 16), expected); usb.close(); return;
                            }
                        } else { usb.close(); return; }
                    }
                }
                usb.close();
            }
            sleep(Duration::from_millis(500)).await;
        }
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    #[ignore = "reflashes the explicitly selected BLE instrument with a verified local App"]
    async fn hardware_ble_fast_app_reflash() {
        let source = hardware_source();
        let id = std::env::var("TINYSPEC_TEST_BLE").expect("Select BLE target");
        let serial = std::env::var("TINYSPEC_TEST_SERIAL").expect("Select target serial");
        let (scan, advertisements) = BleScan::discover(Duration::from_secs(5)).await.unwrap();
        let id = advertisements.iter().find(|a| a.id.eq_ignore_ascii_case(&id)).map(|a| a.id.clone()).unwrap_or(id);
        let mut link = scan.open_upgrade(&id, SERVICE_UUID, VALUE_UUID, UPDATE_UUID).await.unwrap();
        assert!(link.uses_fast_updates(), "New Runtime App characteristic missing");
        let mut runtime = tinyspec_driver::open_ble_runtime_link(Box::new(link.value_transport().unwrap()), Duration::from_secs(4)).await.unwrap();
        let info = ble_runtime_query_checked(runtime.as_mut(), RuntimeQuery::RuntimeInfo).await.unwrap();
        let identity = ble_runtime_query_checked(runtime.as_mut(), RuntimeQuery::Identity).await.unwrap();
        let desc = ble_runtime_query_checked(runtime.as_mut(), RuntimeQuery::Description).await.unwrap();
        assert_eq!(validate_description(&desc, 2).unwrap().as_slice(), serial.as_bytes());
        let selected = source.select_for_device(&info, &identity).unwrap();
        let app_info = ble_runtime_query_checked(runtime.as_mut(), RuntimeQuery::AppInfo).await.unwrap();
        assert_eq!(cstr_ascii(&info[28..]).unwrap(), selected.release.runtime_version);
        assert_eq!(word(&identity, 40), selected.release.ram_base);
        let package = selected.load_app(word(&app_info, 24)).await.unwrap();
        // Explicit opt-in same-version hardware reflash; the desktop's normal
        // newer-version gate remains unchanged. All hash/RAM/layout checks run.
        let began = Instant::now();
        let mut installer = BleInstaller { link: &link, sequence: 1 };
        installer.transfer_with_progress(&package, |stage, sent, total| {
            if sent == total || sent % (16 * 1024) == 0 { println!("{stage}: {sent}/{total}"); }
        }).await.unwrap();
        println!("BLE App verified and rebooted: {} bytes, {:.3}s", package.len(), began.elapsed().as_secs_f64());
        link.close().await.unwrap();
        hardware_verify_usb(&selected.release.runtime_version, Some(selected.release.app_version)).await;
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    #[ignore = "reflashes the explicitly selected BLE IAP Runtime using a verified local bundle"]
    async fn hardware_ble_fast_runtime_reflash() {
        let source = hardware_source();
        let id = std::env::var("TINYSPEC_TEST_BLE").expect("Select BLE target");
        let serial = std::env::var("TINYSPEC_TEST_SERIAL").expect("Select target serial");
        let (scan, _) = BleScan::discover(Duration::from_secs(5)).await.unwrap();
        let mut link = scan.open_iap(&id, IAP_SERVICE_UUID, IAP_VALUE_UUID).await.unwrap();
        assert!(link.uses_fast_updates(), "New IAP RESULT characteristic missing");
        let info = ble_iap_request(&mut link, 1, &[], Duration::from_secs(5)).await.unwrap();
        let identity = ble_iap_request(&mut link, 2, &[], Duration::from_secs(5)).await.unwrap();
        let desc = ble_iap_request(&mut link, 4, &[], Duration::from_secs(5)).await.unwrap();
        assert_eq!(validate_description(&desc, 1).unwrap().as_slice(), serial.as_bytes());
        let selected = source.select_for_device(&info, &identity).unwrap();
        assert_eq!(selected.layout, "ble-v2");
        let protection = ble_iap_request(&mut link, 0x18, &[], Duration::from_secs(5)).await.unwrap();
        check_iap_protection_payload(&protection, "ble-v2", true).unwrap();
        let binary = selected.load_runtime().await.unwrap();
        let mut metadata = Vec::new(); metadata.extend((binary.len() as u32).to_le_bytes());
        metadata.extend(crc32fast::hash(&binary).to_le_bytes()); metadata.extend(1u32.to_le_bytes());
        let began = Instant::now();
        ble_iap_request(&mut link, 0x10, &metadata, Duration::from_secs(35)).await.unwrap();
        ble_iap_request(&mut link, 0x11, &[], Duration::from_secs(35)).await.unwrap();
        for (index, chunk) in binary.chunks(1024).enumerate() {
            let mut payload = ((index * 1024) as u32).to_le_bytes().to_vec(); payload.extend(chunk);
            ble_iap_request(&mut link, 0x12, &payload, Duration::from_secs(35)).await.unwrap();
            if index % 128 == 0 { println!("Runtime: {}/{}", index * 1024 + chunk.len(), binary.len()); }
        }
        ble_iap_request(&mut link, 0x13, &[], Duration::from_secs(35)).await.unwrap();
        ble_iap_request(&mut link, 0x14, &[], Duration::from_secs(35)).await.unwrap();
        link.boot_with_indication(Duration::from_secs(35)).await.unwrap();
        println!("BLE Runtime verified, BOOT indicated and peripheral rebooted: {} bytes, {:.3}s", binary.len(), began.elapsed().as_secs_f64());
        link.close().await.unwrap();
        hardware_verify_usb(&selected.release.runtime_version, None).await;
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    #[ignore = "starts in Runtime and uses only BLE to enter IAP, update, reconnect and verify"]
    async fn hardware_ble_only_runtime_chain() {
        let source=hardware_source();
        let id=std::env::var("TINYSPEC_TEST_BLE").expect("Select BLE Runtime target");
        let began=Instant::now();
        let result=run_ble_runtime_update(&source,&format!("ble:{id}"),|stage,sent,total| {
            if sent==0 || sent==total || sent%(128*1024)==0 { println!("{stage}: {sent}/{total}"); }
        }).await.unwrap();
        assert!(result.runtime_started && result.boot_indication_received);
        println!("BLE-only Runtime chain passed: {} bytes, {}, {:.3}s; App valid={}, running={}",result.bytes,result.runtime_version,began.elapsed().as_secs_f64(),result.app_valid,result.app_running);
    }

    #[test]
    fn ble_snapshot_lengths_mode_identity_and_app_schema_are_checked() {
        let mut data=vec![0u8;192];data[..2].copy_from_slice(&[1,2]);
        for (offset,value) in [(60,2u32),(64,2),(72,2),(104,1),(160,2)] { data[offset..offset+4].copy_from_slice(&value.to_le_bytes()); }
        data[108..117].copy_from_slice(b"tinySpec\0");
        data[124..136].copy_from_slice(b"tinyspec-c3\0");
        data[140..148].copy_from_slice(b"esp32c3\0");
        data[148..160].copy_from_slice(b"0123456789AB");data[167]=1;
        assert_eq!(validate_ble_snapshot(&data).unwrap(),*b"0123456789AB");
        assert!(validate_ble_snapshot(&data[..191]).is_err());
        for offset in [0,1,60,64,72,104,148,160,167] {
            let mut bad=data.clone();bad[offset]=255;
            assert!(validate_ble_snapshot(&bad).is_err(),"offset {offset}");
        }
    }

    #[test]
    fn ble_only_update_rejects_payloads_without_runtime_return_before_mode_change() {
        for version in ["r90","r89","0.1.0","r","r999999999999999999999"] { assert!(!supports_ble_runtime_return(version)); }
        for version in ["r91","r92","r120"] { assert!(supports_ble_runtime_return(version)); }
    }

    fn sample_profile() -> SdkProfile {
        SdkProfile {
            layout: Some("legacy".into()),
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
            layouts: Vec::new(),
            app_id: 0x1001,
            ram_base: 1070224112,
            sdk_profile: None,
            remote_variants: Vec::new(),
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
            .contains("downgrade"));
        // Same-version App reinstall/overwrite is allowed
        app[16..20].copy_from_slice(&94u32.to_le_bytes());
        assert_eq!(
            validate_target(&info, &identity, &app, &release, false).unwrap(),
            63
        );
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

    #[test]
    fn distinguishes_legacy_and_ble_v2_layouts_and_protection_status() {
        let legacy = SdkProfile {
            layout: Some("legacy".into()),
            profile_id: 1414742915,
            boot_profile_id: 1414742890,
            compatible_boot_profiles: vec![1414742876],
            legacy_identity_profiles: HashMap::new(),
            iap_partition_size: 0x30000,
            runtime_address: 0x60000,
            runtime_partition_size: 0x3a0000,
            runtime_region_size: 0x180000,
            app_region_offset: 0x180000,
            app_region_size: 0x220000,
            api_version: 65592,
        };
        let ble_v2 = SdkProfile {
            layout: Some("ble-v2".into()),
            profile_id: 1414742917,
            boot_profile_id: 1414742917,
            compatible_boot_profiles: vec![],
            legacy_identity_profiles: HashMap::new(),
            iap_partition_size: 0x70000,
            runtime_address: 0x90000,
            runtime_partition_size: 0x370000,
            runtime_region_size: 0x200000,
            app_region_offset: 0x200000,
            app_region_size: 0x170000,
            api_version: 65592,
        };
        assert!(validate_audited_layout(&legacy, "legacy").is_ok());
        assert!(validate_audited_layout(&ble_v2, "ble-v2").is_ok());
        assert!(validate_audited_layout(&legacy, "ble-v2").is_err());

        // Build ble-v2 IAP GET_INFO + IDENTITY
        let mut info = [0u8; 60];
        info[0] = 1;
        info[1] = 1;
        for (offset, val) in [
            (4, 0x10000u32),
            (8, 0x70000),
            (12, 0x90000),
            (16, 0x200000),
        ] {
            info[offset..offset + 4].copy_from_slice(&val.to_le_bytes());
        }
        let mut identity = [0u8; 44];
        for (offset, val) in [
            (0, 2u32),
            (4, 2),
            (8, 1414742917),
            (12, 1),
            (16, 1),
            (24, 0x200000),
            (28, 0x200000),
            (32, 0x170000),
        ] {
            identity[offset..offset + 4].copy_from_slice(&val.to_le_bytes());
        }
        assert_eq!(detect_device_layout(&info, &identity), "ble-v2");
        assert!(validate_usb_boot_contract(&info, &identity, &ble_v2).is_ok());
        assert!(validate_usb_boot_contract(&info, &identity, &legacy).is_err());

        // Protection payloads: ble-v2 expects 0x30 + SRP1=1 (0x0330), legacy expects 0x2C (0x032C)
        let make_prot = |ver: u32, ready: u32, sr: u32, err: u32, pending: u32| -> Vec<u8> {
            let mut buf = Vec::with_capacity(20);
            for w in [ver, ready, sr, err, pending] {
                buf.extend_from_slice(&w.to_le_bytes());
            }
            buf
        };
        assert!(check_iap_protection_payload(&make_prot(2, 1, 0x0330, 0, 0), "ble-v2", true).is_ok());
        assert!(check_iap_protection_payload(&make_prot(2, 1, 0x032c, 0, 0), "ble-v2", true).is_err());
        assert!(check_iap_protection_payload(&make_prot(2, 1, 0x032c, 0, 0), "legacy", false).is_ok());
        assert!(check_iap_protection_payload(&make_prot(2, 1, 0x0330, 0, 0), "legacy", false).is_err());
        // calibration_pending with unlocked SR (QE=1 only: 0x0200) is allowed
        assert!(check_iap_protection_payload(&make_prot(2, 0, 0x0200, 0, 1), "ble-v2", true).is_ok());
        // calibration_pending with BP set is rejected
        assert!(check_iap_protection_payload(&make_prot(2, 0, 0x0230, 0, 1), "ble-v2", true).is_err());
        // ready=0 & pending=0 rejected
        assert!(check_iap_protection_payload(&make_prot(2, 0, 0x0330, 0, 0), "ble-v2", true).is_err());
    }

    #[test]
    fn parses_cos_firmware_index_empty_and_dual_layout_and_rejects_invalid() {
        // 1. Initial unpublished index -> "noUpdates"
        let empty_index = br#"{
            "schema": "tinyspec.firmware-index.v1",
            "product": "tinySpec",
            "target": "tinyspec-c3",
            "channel": "stable",
            "latest": null,
            "releases": []
        }"#;
        assert_eq!(parse_cos_firmware_index(empty_index).err(), Some("noUpdates"));

        // 2. Valid dual-layout index with integer contract IDs
        let rt_legacy_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let app_legacy_sha = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let rt_ble_sha = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
        let app_ble_sha = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
        let valid_index = format!(
            r#"{{
                "schema": "tinyspec.firmware-index.v1",
                "product": "tinySpec",
                "target": "tinyspec-c3",
                "channel": "stable",
                "latest": "v2.3",
                "releases": [{{
                    "id": "v2.3",
                    "sdk_version": "v2.3",
                    "published_at": "2026-12-25T10:00:00Z",
                    "notes": "COS test release",
                    "validation": {{ "boards": ["tinyspec-c3"] }},
                    "variants": [
                        {{
                            "layout": "ble-v2",
                            "profile": {{
                                "layout": "ble-v2",
                                "profile_id": 1414742917,
                                "boot_profile_id": 1414742917,
                                "compatible_boot_profiles": [],
                                "legacy_identity_profiles": {{}},
                                "iap_partition_size": 458752,
                                "runtime_address": 589824,
                                "runtime_partition_size": 3604480,
                                "runtime_region_size": 2097152,
                                "app_region_offset": 2097152,
                                "app_region_size": 1507328,
                                "api_version": 65592
                            }},
                            "profile_id": 1414742917,
                            "boot_profile_id": 1414742917,
                            "ram_base": 1070224112,
                            "runtime_version": "r95",
                            "app_id": 4097,
                            "app_version": 168,
                            "min_runtime_api": 65592,
                            "runtime": {{
                                "url": "https://{COS_HOST}/firmware/releases/v2.3/ble-v2/tinyspec_runtime.bin",
                                "size": 912345,
                                "sha256": "{rt_ble_sha}"
                            }},
                            "app": {{
                                "url": "https://{COS_HOST}/firmware/releases/v2.3/ble-v2/hello.xapp",
                                "size": 326705,
                                "sha256": "{app_ble_sha}",
                                "runtime_sha256": "{rt_ble_sha}"
                            }}
                        }},
                        {{
                            "layout": "legacy",
                            "profile": {{
                                "layout": "legacy",
                                "profile_id": 1414742915,
                                "boot_profile_id": 1414742890,
                                "compatible_boot_profiles": [1414742876],
                                "legacy_identity_profiles": {{}},
                                "iap_partition_size": 196608,
                                "runtime_address": 393216,
                                "runtime_partition_size": 3801088,
                                "runtime_region_size": 1572864,
                                "app_region_offset": 1572864,
                                "app_region_size": 2228224,
                                "api_version": 65592
                            }},
                            "profile_id": 1414742915,
                            "boot_profile_id": 1414742890,
                            "ram_base": 1070224112,
                            "runtime_version": "r95",
                            "app_id": 4097,
                            "app_version": 168,
                            "min_runtime_api": 65592,
                            "runtime": {{
                                "url": "https://{COS_HOST}/firmware/releases/v2.3/legacy/tinyspec_runtime.bin",
                                "size": 880123,
                                "sha256": "{rt_legacy_sha}"
                            }},
                            "app": {{
                                "url": "https://{COS_HOST}/firmware/releases/v2.3/legacy/hello.xapp",
                                "size": 326705,
                                "sha256": "{app_legacy_sha}",
                                "runtime_sha256": "{rt_legacy_sha}"
                            }}
                        }}
                    ]
                }}]
            }}"#
        );
        let parsed = parse_cos_firmware_index(valid_index.as_bytes()).expect("valid COS index");
        assert_eq!(parsed.tag, "v2.3");
        assert_eq!(parsed.runtime_version, "r95");
        assert_eq!(parsed.app_version, 168);
        assert_eq!(parsed.min_runtime_api, "0x00010038");
        assert_eq!(parsed.app_id, 0x1001);
        assert_eq!(parsed.layouts.len(), 2);
        assert_eq!(parsed.layouts[0].layout, "legacy");
        assert_eq!(parsed.layouts[1].layout, "ble-v2");
        assert_eq!(parsed.remote_variants.len(), 2);
        assert_eq!(parsed.remote_variants[0].runtime_size, Some(880123));
        assert_eq!(parsed.remote_variants[1].runtime_size, Some(912345));

        // 2b. Bilingual notes object + structured changelog (matches live COS firmware v2.3+)
        let localized_index = valid_index.replace(
            r#""notes": "COS test release""#,
            r#""notes": { "zh-CN": "中文固件说明", "en": "English firmware notes" }, "changelog": { "added": [] }, "upgrade_notes": [{ "zh-CN": "先升级 Runtime", "en": "Upgrade Runtime first" }], "known_issues": []"#,
        );
        let parsed_localized =
            parse_cos_firmware_index(localized_index.as_bytes()).expect("localized COS index");
        assert_eq!(parsed_localized.tag, "v2.3");
        assert_eq!(parsed_localized.name.as_deref(), Some("中文固件说明"));
        assert_eq!(parsed_localized.layouts.len(), 2);

        // 3. Reject unknown schema, wrong host, wrong extension, mismatched runtime_sha256
        assert_eq!(
            parse_cos_firmware_index(
                valid_index
                    .replace("tinyspec.firmware-index.v1", "tinyspec.firmware-index.v2")
                    .as_bytes()
            )
            .err(),
            Some("metadata")
        );
        assert_eq!(
            parse_cos_firmware_index(
                valid_index
                    .replace(COS_HOST, "evil.example.com")
                    .as_bytes()
            )
            .err(),
            Some("metadata")
        );
        assert_eq!(
            parse_cos_firmware_index(
                valid_index
                    .replace("hello.xapp", "hello.bin")
                    .as_bytes()
            )
            .err(),
            Some("metadata")
        );
        assert_eq!(
            parse_cos_firmware_index(
                valid_index
                    .replace(&format!(r#""runtime_sha256": "{rt_ble_sha}""#), &format!(r#""runtime_sha256": "{rt_legacy_sha}""#))
                    .as_bytes()
            )
            .err(),
            Some("metadata")
        );
    }

    #[test]
    fn runtime_downgrade_guard_compares_numeric_revisions() {
        assert!(check_runtime_no_downgrade("r95", "r94").is_err());
        assert!(check_runtime_no_downgrade("r100", "r99").is_err());
        assert!(check_runtime_no_downgrade("r95", "r95").is_ok());
        assert!(check_runtime_no_downgrade("r95", "r100").is_ok());
    }

    #[tokio::test]
    #[ignore = "contacts the public SDK repositories"]
    async fn public_sdk_mirrors_publish_matching_metadata() {
        let [_cos, gitee, github] = check_sdk_releases().await.unwrap();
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
