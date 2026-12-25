use crate::measurement::MeasurementState;
use reqwest::{redirect, Client, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex;

#[derive(Default)]
pub struct AppUpdateLock(Mutex<()>);

const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const COS_HOST: &str = "tinspec-1391837347.cos.ap-guangzhou.myqcloud.com";
const COS_SOFTWARE_INDEX_URL: &str =
    "https://tinspec-1391837347.cos.ap-guangzhou.myqcloud.com/software/latest.json";
const COS_SOFTWARE_SCHEMA: &str = "tinyspec.software-index.v1";
const COS_SOFTWARE_PRODUCT: &str = "XANJEE TinySpec Studio";
const GITEE_SOFTWARE_RELEASE_URL: &str =
    "https://gitee.com/api/v5/repos/orvyn/tinyspec-desk-app/releases/latest";
const GITHUB_SOFTWARE_RELEASE_URL: &str =
    "https://api.github.com/repos/OrvynAI/tinySpec-desk-app/releases/latest";

const MAX_INDEX_BYTES: usize = 512 * 1024;
const MAX_INSTALLER_BYTES: u64 = 200 * 1024 * 1024;
const APP_UPDATE_PROGRESS_EVENT: &str = "app-update-progress";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LocalizedText {
    Plain(String),
    Localized(HashMap<String, String>),
}

impl LocalizedText {
    pub fn preferred_text(&self) -> Option<String> {
        match self {
            LocalizedText::Plain(text) => {
                let trimmed = text.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }
            LocalizedText::Localized(map) => {
                for key in ["zh-CN", "zh", "en"] {
                    if let Some(value) = map.get(key) {
                        let trimmed = value.trim();
                        if !trimmed.is_empty() {
                            return Some(trimmed.to_string());
                        }
                    }
                }
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                for key in keys {
                    if let Some(value) = map.get(key) {
                        let trimmed = value.trim();
                        if !trimmed.is_empty() {
                            return Some(trimmed.to_string());
                        }
                    }
                }
                None
            }
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppChangelogEntry {
    pub category: String,
    pub title: LocalizedText,
    pub details: LocalizedText,
    pub scope: LocalizedText,
    pub validation: LocalizedText,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppChangelog {
    pub summary: LocalizedText,
    pub changes: Vec<AppChangelogEntry>,
    #[serde(default, alias = "known_issues")]
    pub known_issues: Vec<LocalizedText>,
    #[serde(default, alias = "upgrade_notes")]
    pub upgrade_notes: Vec<LocalizedText>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateRelease {
    pub version: String,
    pub published_at: Option<String>,
    pub notes: Option<LocalizedText>,
    pub changelog: Option<AppChangelog>,
    pub filename: String,
    pub url: String,
    pub size: Option<u64>,
    pub sha256: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateSourceStatus {
    pub name: &'static str,
    pub status: &'static str,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateCheckResult {
    pub current_version: String,
    pub target: &'static str,
    pub update_available: bool,
    pub source: Option<&'static str>,
    pub release: Option<AppUpdateRelease>,
    pub checked_sources: Vec<AppUpdateSourceStatus>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppUpdateProgress {
    stage: &'static str,
    downloaded_bytes: u64,
    total_bytes: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInstallResult {
    pub mode: &'static str,
    pub version: String,
    pub installer_path: String,
}

#[derive(Deserialize)]
struct CosSoftwareIndex {
    schema: String,
    product: String,
    channel: String,
    latest: Option<String>,
    releases: Vec<CosSoftwareRelease>,
}

#[derive(Deserialize)]
struct CosSoftwareRelease {
    id: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    notes: Option<LocalizedText>,
    #[serde(default)]
    changelog: Option<AppChangelog>,
    artifacts: HashMap<String, CosSoftwareArtifact>,
}

#[derive(Deserialize)]
struct CosSoftwareArtifact {
    filename: String,
    url: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct MirrorReleaseAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: Option<u64>,
}

#[derive(Deserialize)]
struct MirrorRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<MirrorReleaseAsset>,
}

fn current_target() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-x64"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x64"
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    )))]
    {
        "unsupported"
    }
}

fn expected_extension_for_target(target: &str) -> Option<&'static str> {
    match target {
        "macos-arm64" | "macos-x64" => Some(".dmg"),
        "windows-x64" => Some(".exe"),
        _ => None,
    }
}

fn parse_semver(version: &str) -> Option<(u32, u32, u32)> {
    let clean = version.trim().strip_prefix('v').unwrap_or(version.trim());
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn is_newer_version(candidate: &str, current: &str) -> bool {
    match (parse_semver(candidate), parse_semver(current)) {
        (Some(cand), Some(curr)) => cand > curr,
        _ => false,
    }
}

fn is_lowercase_sha256(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn is_safe_filename(name: &str, expected_ext: &str) -> bool {
    !name.is_empty()
        && name.len() <= 180
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
        && name.ends_with(expected_ext)
}

fn allowed_software_url(url: &Url) -> bool {
    if url.scheme() != "https" {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    host == COS_HOST
        || host == "api.github.com"
        || host == "github.com"
        || host == "gitee.com"
        || host == "raw.githubusercontent.com"
        || host == "objects.githubusercontent.com"
        || host == "release-assets.githubusercontent.com"
        || host.ends_with(".githubusercontent.com")
        || host == "raw.giteeusercontent.com"
        || host.ends_with(".giteeusercontent.com")
}

fn update_client() -> Result<Client, String> {
    Client::builder()
        .user_agent(format!("XANJEE-TinySpec-Studio/{CURRENT_VERSION}"))
        .timeout(Duration::from_secs(300))
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 6 && allowed_software_url(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|error| error.to_string())
}

async fn fetch_small_bytes(client: &Client, url: &str) -> Result<Vec<u8>, &'static str> {
    let mut response = client
        .get(url)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|_| "network")?;
    if !response.status().is_success() {
        return Err(match response.status().as_u16() {
            404 => "missing",
            429 => "rateLimited",
            _ => "network",
        });
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "network")? {
        if chunk.len() > MAX_INDEX_BYTES.saturating_sub(bytes.len()) {
            return Err("metadata");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn parse_cos_software_index(
    bytes: &[u8],
    target: &str,
) -> Result<Option<AppUpdateRelease>, &'static str> {
    let expected_ext = expected_extension_for_target(target).ok_or("unsupported")?;
    let index: CosSoftwareIndex = serde_json::from_slice(bytes).map_err(|_| "metadata")?;
    if index.schema != COS_SOFTWARE_SCHEMA
        || index.product != COS_SOFTWARE_PRODUCT
        || index.channel != "stable"
    {
        return Err("metadata");
    }
    let Some(latest_id) = index.latest.as_deref() else {
        return Ok(None);
    };
    let record = index
        .releases
        .into_iter()
        .find(|entry| entry.id == latest_id)
        .ok_or("metadata")?;
    if parse_semver(&record.id).is_none() {
        return Err("metadata");
    }
    let artifact = record.artifacts.get(target).ok_or("metadata")?;
    let Ok(parsed_url) = Url::parse(&artifact.url) else {
        return Err("metadata");
    };
    if !is_safe_filename(&artifact.filename, expected_ext)
        || parsed_url.scheme() != "https"
        || parsed_url.host_str() != Some(COS_HOST)
        || artifact.size == 0
        || artifact.size > MAX_INSTALLER_BYTES
        || !is_lowercase_sha256(&artifact.sha256)
    {
        return Err("metadata");
    }
    Ok(Some(AppUpdateRelease {
        version: record.id,
        published_at: record.published_at,
        notes: record.notes,
        changelog: record.changelog,
        filename: artifact.filename.clone(),
        url: artifact.url.clone(),
        size: Some(artifact.size),
        sha256: artifact.sha256.clone(),
    }))
}

fn parse_sha256sums(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim().to_ascii_lowercase();
        let rest = parts.next()?.trim();
        let entry_name = rest.strip_prefix('*').unwrap_or(rest).trim();
        let basename = Path::new(entry_name)
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or(entry_name);
        if basename == filename && is_lowercase_sha256(&hash) {
            return Some(hash);
        }
    }
    None
}

fn asset_matches_target(name: &str, target: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match target {
        "macos-arm64" => {
            lower.ends_with(".dmg") && (lower.contains("aarch64") || lower.contains("arm64"))
        }
        "macos-x64" => {
            lower.ends_with(".dmg")
                && (lower.contains("x64") || lower.contains("x86_64") || lower.contains("intel"))
        }
        "windows-x64" => {
            lower.ends_with(".exe")
                && (lower.contains("x64") || lower.contains("x86_64") || lower.contains("setup"))
        }
        _ => false,
    }
}

async fn lookup_mirror_software(
    client: &Client,
    release_api_url: &str,
    target: &str,
) -> Result<Option<AppUpdateRelease>, &'static str> {
    let expected_ext = expected_extension_for_target(target).ok_or("unsupported")?;
    let bytes = fetch_small_bytes(client, release_api_url).await?;
    let release: MirrorRelease = serde_json::from_slice(&bytes).map_err(|_| "metadata")?;
    if release.draft || release.prerelease || parse_semver(&release.tag_name).is_none() {
        return Err("metadata");
    }
    let asset = release
        .assets
        .iter()
        .find(|item| asset_matches_target(&item.name, target))
        .ok_or("missing")?;
    if !is_safe_filename(&asset.name, expected_ext) {
        return Err("metadata");
    }
    let sums_asset = release
        .assets
        .iter()
        .find(|item| item.name == "SHA256SUMS.txt")
        .ok_or("metadata")?;
    let Ok(asset_url) = Url::parse(&asset.browser_download_url) else {
        return Err("metadata");
    };
    let Ok(sums_url) = Url::parse(&sums_asset.browser_download_url) else {
        return Err("metadata");
    };
    if !allowed_software_url(&asset_url) || !allowed_software_url(&sums_url) {
        return Err("metadata");
    }
    let sums_bytes = fetch_small_bytes(client, sums_url.as_str()).await?;
    let sums_text = std::str::from_utf8(&sums_bytes).map_err(|_| "metadata")?;
    let sha256 = parse_sha256sums(sums_text, &asset.name).ok_or("metadata")?;
    if asset.size.is_some_and(|s| s == 0 || s > MAX_INSTALLER_BYTES) {
        return Err("metadata");
    }
    Ok(Some(AppUpdateRelease {
        version: release.tag_name,
        published_at: release.published_at.or(release.created_at),
        notes: release.body.map(LocalizedText::Plain),
        changelog: None,
        filename: asset.name.clone(),
        url: asset.browser_download_url.clone(),
        size: asset.size,
        sha256,
    }))
}

#[tauri::command]
pub async fn check_app_update() -> Result<AppUpdateCheckResult, String> {
    let target = current_target();
    if target == "unsupported" {
        return Ok(AppUpdateCheckResult {
            current_version: CURRENT_VERSION.to_string(),
            target,
            update_available: false,
            source: None,
            release: None,
            checked_sources: Vec::new(),
        });
    }

    let client = update_client()?;
    let mut checked_sources = Vec::new();

    // 1. COS has highest priority
    match fetch_small_bytes(&client, COS_SOFTWARE_INDEX_URL).await {
        Ok(bytes) => match parse_cos_software_index(&bytes, target) {
            Ok(Some(release)) => {
                checked_sources.push(AppUpdateSourceStatus {
                    name: "COS",
                    status: "ok",
                });
                let update_available = is_newer_version(&release.version, CURRENT_VERSION);
                return Ok(AppUpdateCheckResult {
                    current_version: CURRENT_VERSION.to_string(),
                    target,
                    update_available,
                    source: Some("COS"),
                    release: Some(release),
                    checked_sources,
                });
            }
            Ok(None) => {
                checked_sources.push(AppUpdateSourceStatus {
                    name: "COS",
                    status: "noUpdates",
                });
            }
            Err(code) => {
                checked_sources.push(AppUpdateSourceStatus {
                    name: "COS",
                    status: code,
                });
            }
        },
        Err(code) => {
            checked_sources.push(AppUpdateSourceStatus {
                name: "COS",
                status: code,
            });
        }
    }

    // 2. Fallback to Gitee, then GitHub
    for (name, url) in [
        ("Gitee", GITEE_SOFTWARE_RELEASE_URL),
        ("GitHub", GITHUB_SOFTWARE_RELEASE_URL),
    ] {
        match lookup_mirror_software(&client, url, target).await {
            Ok(Some(release)) => {
                checked_sources.push(AppUpdateSourceStatus { name, status: "ok" });
                let update_available = is_newer_version(&release.version, CURRENT_VERSION);
                return Ok(AppUpdateCheckResult {
                    current_version: CURRENT_VERSION.to_string(),
                    target,
                    update_available,
                    source: Some(name),
                    release: Some(release),
                    checked_sources,
                });
            }
            Ok(None) => {
                checked_sources.push(AppUpdateSourceStatus {
                    name,
                    status: "noUpdates",
                });
            }
            Err(code) => {
                checked_sources.push(AppUpdateSourceStatus { name, status: code });
            }
        }
    }

    Ok(AppUpdateCheckResult {
        current_version: CURRENT_VERSION.to_string(),
        target,
        update_available: false,
        source: None,
        release: None,
        checked_sources,
    })
}

fn emit_app_progress(
    app: &AppHandle,
    stage: &'static str,
    downloaded_bytes: u64,
    total_bytes: u64,
) {
    let _ = app.emit(
        APP_UPDATE_PROGRESS_EVENT,
        AppUpdateProgress {
            stage,
            downloaded_bytes,
            total_bytes,
        },
    );
}

#[cfg(target_os = "macos")]
fn current_macos_app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let macos_dir = exe.parent()?;
    if macos_dir.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let app_bundle = contents_dir.parent()?;
    if app_bundle.extension()?.to_str()? != "app" {
        return None;
    }
    // Never overwrite a build tree app bundle during local development.
    let bundle_str = app_bundle.to_string_lossy();
    if bundle_str.contains("/target/") || bundle_str.starts_with("/Volumes/") {
        return None;
    }
    Some(app_bundle.to_path_buf())
}

#[cfg(target_os = "macos")]
fn shell_quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(target_os = "macos")]
fn install_macos_dmg(dmg_path: &Path) -> Result<&'static str, String> {
    use std::process::Command;

    let mount_point = std::env::temp_dir().join(format!(
        "xanjee-tinyspec-studio-mount-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&mount_point);
    fs::create_dir_all(&mount_point).map_err(|error| error.to_string())?;

    let attach = Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mount_point)
        .arg(dmg_path)
        .output()
        .map_err(|error| format!("Failed to mount DMG: {error}"))?;
    if !attach.status.success() {
        let _ = fs::remove_dir_all(&mount_point);
        return Err(format!(
            "Failed to mount DMG: {}",
            String::from_utf8_lossy(&attach.stderr).trim()
        ));
    }

    let find_app = || -> Option<PathBuf> {
        let entries = fs::read_dir(&mount_point).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("app") {
                return Some(path);
            }
        }
        None
    };

    let Some(mounted_app) = find_app() else {
        let _ = Command::new("hdiutil")
            .args(["detach", "-quiet"])
            .arg(&mount_point)
            .status();
        let _ = fs::remove_dir_all(&mount_point);
        return Err("Mounted DMG does not contain an application bundle".into());
    };

    // Verify ad-hoc / Developer ID code signature before replacing anything.
    let verify = Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&mounted_app)
        .output()
        .map_err(|error| format!("Failed to run codesign verification: {error}"))?;
    if !verify.status.success() {
        let _ = Command::new("hdiutil")
            .args(["detach", "-quiet"])
            .arg(&mount_point)
            .status();
        let _ = fs::remove_dir_all(&mount_point);
        return Err(format!(
            "Downloaded application failed signature verification: {}",
            String::from_utf8_lossy(&verify.stderr).trim()
        ));
    }

    // Check whether we can replace the running .app bundle in-place.
    if let Some(target_app) = current_macos_app_bundle() {
        if let Some(parent_dir) = target_app.parent() {
            let probe = parent_dir.join(format!(".xanjee-update-probe-{}", std::process::id()));
            let writable = File::create(&probe).is_ok();
            let _ = fs::remove_file(&probe);
            if writable {
                let pid = std::process::id();
                let backup = target_app.with_extension("app.bak");
                let script = format!(
                    "while kill -0 {pid} 2>/dev/null; do sleep 0.2; done; \
                     rm -rf {bak}; \
                     if mv {dst} {bak}; then \
                       if ditto {src} {dst}; then \
                         rm -rf {bak}; \
                         hdiutil detach {mnt} -quiet >/dev/null 2>&1 || true; \
                         rmdir {mnt} >/dev/null 2>&1 || true; \
                         open -a {dst}; \
                       else \
                         rm -rf {dst}; \
                         mv {bak} {dst}; \
                         hdiutil detach {mnt} -quiet >/dev/null 2>&1 || true; \
                         open {dmg}; \
                       fi; \
                     else \
                       hdiutil detach {mnt} -quiet >/dev/null 2>&1 || true; \
                       open {dmg}; \
                     fi",
                    pid = pid,
                    src = shell_quote(&mounted_app),
                    dst = shell_quote(&target_app),
                    bak = shell_quote(&backup),
                    mnt = shell_quote(&mount_point),
                    dmg = shell_quote(dmg_path),
                );
                Command::new("/bin/sh")
                    .args(["-c", &format!("nohup /bin/sh -c {} >/dev/null 2>&1 &", shell_quote(Path::new(&script)))])
                    .spawn()
                    .map_err(|error| format!("Failed to start macOS updater helper: {error}"))?;
                return Ok("autoRestarting");
            }
        }
    }

    // Fallback when running from dev tree or non-writable folder: detach temp mount and open verified DMG.
    let _ = Command::new("hdiutil")
        .args(["detach", "-quiet"])
        .arg(&mount_point)
        .status();
    let _ = fs::remove_dir_all(&mount_point);
    Command::new("open")
        .arg(dmg_path)
        .spawn()
        .map_err(|error| format!("Failed to open verified DMG: {error}"))?;
    Ok("openedInstaller")
}

#[cfg(target_os = "windows")]
fn install_windows_exe(exe_path: &Path) -> Result<&'static str, String> {
    std::process::Command::new(exe_path)
        .spawn()
        .map_err(|error| format!("Failed to launch Windows installer: {error}"))?;
    Ok("autoRestarting")
}

#[tauri::command]
pub async fn download_and_install_app_update(
    app: AppHandle,
    state: State<'_, MeasurementState>,
    lock: State<'_, AppUpdateLock>,
    version: String,
    url: String,
    sha256: String,
    size: Option<u64>,
    filename: String,
) -> Result<AppUpdateInstallResult, String> {
    let _guard = lock
        .0
        .try_lock()
        .map_err(|_| "A software update is already in progress".to_string())?;

    let target = current_target();
    let expected_ext = expected_extension_for_target(target)
        .ok_or_else(|| "Automatic updates are not supported on this platform".to_string())?;
    if !is_newer_version(&version, CURRENT_VERSION) {
        return Err(format!(
            "Target version {version} is not newer than current version v{CURRENT_VERSION}"
        ));
    }
    let expected_sha = sha256.trim().to_ascii_lowercase();
    if !is_lowercase_sha256(&expected_sha) {
        return Err("Invalid installer SHA-256 digest".into());
    }
    if !is_safe_filename(&filename, expected_ext) {
        return Err("Invalid installer filename".into());
    }
    let parsed_url = Url::parse(&url).map_err(|_| "Invalid installer download URL".to_string())?;
    if !allowed_software_url(&parsed_url) {
        return Err("Refusing to download software update from untrusted host".into());
    }
    if size.is_some_and(|s| s == 0 || s > MAX_INSTALLER_BYTES) {
        return Err("Unexpected installer size".into());
    }

    let client = update_client()?;
    let mut response = client
        .get(parsed_url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("Failed to download update: {error}"))?;

    let total_bytes = size.or_else(|| response.content_length()).unwrap_or(0);
    if total_bytes > MAX_INSTALLER_BYTES {
        return Err("Installer exceeds maximum allowed size".into());
    }

    let update_dir = std::env::temp_dir().join("xanjee-tinyspec-studio-update");
    fs::create_dir_all(&update_dir).map_err(|error| error.to_string())?;
    let installer_path = update_dir.join(&filename);
    let temp_path = update_dir.join(format!("{filename}.part"));
    let _ = fs::remove_file(&temp_path);

    let mut file = File::create(&temp_path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now();
    emit_app_progress(&app, "downloading", 0, total_bytes);

    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("Download interrupted: {error}"))?
    {
        downloaded = downloaded
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| "Installer size overflow".to_string())?;
        if downloaded > MAX_INSTALLER_BYTES {
            let _ = fs::remove_file(&temp_path);
            return Err("Installer exceeded maximum allowed size".into());
        }
        file.write_all(&chunk).map_err(|error| {
            let _ = fs::remove_file(&temp_path);
            error.to_string()
        })?;
        hasher.update(&chunk);
        if downloaded == total_bytes || last_emit.elapsed() >= Duration::from_millis(120) {
            emit_app_progress(&app, "downloading", downloaded, total_bytes);
            last_emit = Instant::now();
        }
    }
    file.flush().map_err(|error| error.to_string())?;
    drop(file);

    emit_app_progress(&app, "verifying", downloaded, downloaded);
    if let Some(expected_size) = size {
        if downloaded != expected_size {
            let _ = fs::remove_file(&temp_path);
            return Err(format!(
                "Downloaded size mismatch: expected {expected_size} bytes, got {downloaded} bytes"
            ));
        }
    }
    let actual_sha: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual_sha != expected_sha {
        let _ = fs::remove_file(&temp_path);
        return Err("Installer SHA-256 checksum verification failed".into());
    }

    let _ = fs::remove_file(&installer_path);
    fs::rename(&temp_path, &installer_path).map_err(|error| error.to_string())?;

    // Release any active instrument session before upgrading.
    {
        let mut guard = state.lock().await;
        if guard.is_connected() {
            guard
                .disconnect_and_notify(&app, "released", "Released session for software update".into())
                .await;
        }
    }

    emit_app_progress(&app, "installing", downloaded, downloaded);

    let mode = {
        #[cfg(target_os = "macos")]
        {
            install_macos_dmg(&installer_path)?
        }
        #[cfg(target_os = "windows")]
        {
            install_windows_exe(&installer_path)?
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            return Err("Automatic installation is not supported on this platform".into());
        }
    };

    if mode == "autoRestarting" {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            handle.exit(0);
        });
    }

    Ok(AppUpdateInstallResult {
        mode,
        version,
        installer_path: installer_path.to_string_lossy().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_update_lock_has_distinct_type_id_from_upgrade_lock() {
        assert_ne!(
            std::any::TypeId::of::<AppUpdateLock>(),
            std::any::TypeId::of::<crate::releases::UpgradeLock>()
        );
    }

    #[test]
    fn compares_semver_tags_correctly() {
        assert!(is_newer_version("v0.1.3", "0.1.2"));
        assert!(is_newer_version("v0.2.0", "0.1.9"));
        assert!(is_newer_version("v1.0.0", "0.9.9"));
        assert!(!is_newer_version("v0.1.2", "0.1.2"));
        assert!(!is_newer_version("v0.1.1", "0.1.2"));
        assert!(!is_newer_version("invalid", "0.1.2"));
    }

    #[test]
    fn parses_cos_software_index_empty_and_valid_and_rejects_invalid() {
        let empty = br#"{
            "schema": "tinyspec.software-index.v1",
            "product": "XANJEE TinySpec Studio",
            "channel": "stable",
            "latest": null,
            "releases": []
        }"#;
        assert!(parse_cos_software_index(empty, "macos-arm64").unwrap().is_none());

        let sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let valid = format!(
            r#"{{
                "schema": "tinyspec.software-index.v1",
                "product": "XANJEE TinySpec Studio",
                "channel": "stable",
                "latest": "v0.2.0",
                "releases": [{{
                    "id": "v0.2.0",
                    "published_at": "2026-12-25T12:00:00Z",
                    "notes": "Release notes",
                    "changelog": {{
                        "summary": "Added COS auto-update",
                        "changes": [{{
                            "category": "added",
                            "title": "Auto update",
                            "details": "Checks COS first",
                            "scope": "Desktop app",
                            "validation": "Unit tested"
                        }}],
                        "known_issues": [],
                        "upgrade_notes": []
                    }},
                    "artifacts": {{
                        "macos-arm64": {{
                            "filename": "XANJEE TinySpec Studio_0.2.0_aarch64.dmg",
                            "url": "https://{COS_HOST}/software/releases/v0.2.0/macos-arm64/XANJEE%20TinySpec%20Studio_0.2.0_aarch64.dmg",
                            "size": 12345678,
                            "sha256": "{sha}"
                        }},
                        "macos-x64": {{
                            "filename": "XANJEE TinySpec Studio_0.2.0_x64.dmg",
                            "url": "https://{COS_HOST}/software/releases/v0.2.0/macos-x64/XANJEE%20TinySpec%20Studio_0.2.0_x64.dmg",
                            "size": 13345678,
                            "sha256": "{sha}"
                        }},
                        "windows-x64": {{
                            "filename": "XANJEE TinySpec Studio_0.2.0_x64-setup.exe",
                            "url": "https://{COS_HOST}/software/releases/v0.2.0/windows-x64/XANJEE%20TinySpec%20Studio_0.2.0_x64-setup.exe",
                            "size": 14345678,
                            "sha256": "{sha}"
                        }}
                    }}
                }}]
            }}"#
        );
        let mac = parse_cos_software_index(valid.as_bytes(), "macos-arm64")
            .unwrap()
            .expect("macos-arm64 artifact");
        assert_eq!(mac.version, "v0.2.0");
        assert_eq!(mac.size, Some(12345678));
        assert_eq!(
            mac.changelog.as_ref().unwrap().summary,
            LocalizedText::Plain("Added COS auto-update".to_string())
        );

        let localized = format!(
            r#"{{
                "schema": "tinyspec.software-index.v1",
                "product": "XANJEE TinySpec Studio",
                "channel": "stable",
                "latest": "v0.2.1",
                "releases": [{{
                    "id": "v0.2.1",
                    "public_commit": "0123456789abcdef0123456789abcdef01234567",
                    "published_at": "2026-12-25T12:00:00Z",
                    "notes": {{
                        "zh-CN": "中文完整发行说明",
                        "en": "English full release notes"
                    }},
                    "validation": {{
                        "zh-CN": "已通过本地验证",
                        "en": "Passed local checks"
                    }},
                    "changelog": {{
                        "summary": {{
                            "zh-CN": "支持双语更新说明",
                            "en": "Support bilingual release notes"
                        }},
                        "changes": [{{
                            "category": "added",
                            "title": {{ "zh-CN": "双语清单解析", "en": "Bilingual manifest parsing" }},
                            "details": {{ "zh-CN": "支持中英文对象格式", "en": "Supports zh-CN and en object format" }},
                            "scope": {{ "zh-CN": "桌面端更新", "en": "Desktop updater" }},
                            "validation": {{ "zh-CN": "单元测试通过", "en": "Unit tests passed" }}
                        }}],
                        "known_issues": [{{ "zh-CN": "无", "en": "None" }}],
                        "upgrade_notes": [{{ "zh-CN": "直接覆盖安装", "en": "Install directly" }}]
                    }},
                    "artifacts": {{
                        "macos-arm64": {{
                            "filename": "XANJEE TinySpec Studio_0.2.1_aarch64.dmg",
                            "url": "https://{COS_HOST}/software/releases/v0.2.1/macos-arm64/XANJEE%20TinySpec%20Studio_0.2.1_aarch64.dmg",
                            "size": 12345678,
                            "sha256": "{sha}"
                        }},
                        "macos-x64": {{
                            "filename": "XANJEE TinySpec Studio_0.2.1_x64.dmg",
                            "url": "https://{COS_HOST}/software/releases/v0.2.1/macos-x64/XANJEE%20TinySpec%20Studio_0.2.1_x64.dmg",
                            "size": 13345678,
                            "sha256": "{sha}"
                        }},
                        "windows-x64": {{
                            "filename": "XANJEE TinySpec Studio_0.2.1_x64-setup.exe",
                            "url": "https://{COS_HOST}/software/releases/v0.2.1/windows-x64/XANJEE%20TinySpec%20Studio_0.2.1_x64-setup.exe",
                            "size": 14345678,
                            "sha256": "{sha}"
                        }}
                    }}
                }}]
            }}"#
        );
        let mac_localized = parse_cos_software_index(localized.as_bytes(), "macos-arm64")
            .unwrap()
            .expect("localized macos-arm64 artifact");
        assert_eq!(mac_localized.version, "v0.2.1");
        assert_eq!(
            mac_localized.notes.as_ref().and_then(LocalizedText::preferred_text).as_deref(),
            Some("中文完整发行说明")
        );
        let changelog = mac_localized.changelog.as_ref().expect("localized changelog");
        assert_eq!(changelog.summary.preferred_text().as_deref(), Some("支持双语更新说明"));
        assert_eq!(changelog.changes.len(), 1);
        assert_eq!(changelog.known_issues.len(), 1);
        assert_eq!(changelog.upgrade_notes.len(), 1);

        let win = parse_cos_software_index(valid.as_bytes(), "windows-x64")
            .unwrap()
            .expect("windows-x64 artifact");
        assert!(win.filename.ends_with(".exe"));

        // Reject wrong schema / untrusted host / bad extension
        assert_eq!(
            parse_cos_software_index(valid.replace("software-index.v1", "software-index.v2").as_bytes(), "macos-arm64").err(),
            Some("metadata")
        );
        assert_eq!(
            parse_cos_software_index(valid.replace(COS_HOST, "evil.example.com").as_bytes(), "macos-arm64").err(),
            Some("metadata")
        );
        assert_eq!(
            parse_cos_software_index(valid.replace(".dmg", ".zip").as_bytes(), "macos-arm64").err(),
            Some("metadata")
        );
    }

    #[test]
    fn parses_sha256sums_lines() {
        let sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let text = format!("{sha}  XANJEE_0.2.0_aarch64.dmg\n{sha} *XANJEE_0.2.0_x64-setup.exe\n");
        assert_eq!(
            parse_sha256sums(&text, "XANJEE_0.2.0_aarch64.dmg").as_deref(),
            Some(sha)
        );
        assert_eq!(
            parse_sha256sums(&text, "XANJEE_0.2.0_x64-setup.exe").as_deref(),
            Some(sha)
        );
        assert!(parse_sha256sums(&text, "other.dmg").is_none());
    }
}
