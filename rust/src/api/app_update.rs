//! Public Luna release discovery and resumable, integrity-checked APK transfer.
use ring::digest::{Context, Digest, SHA256};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::api::provider_config::{block_on_http, read_bounded_bytes};

const REPO: &str = "https://github.com/younai666/luna";
const API: &str = "https://api.github.com/repos/younai666/luna/releases?per_page=30";
const MAX_METADATA: u64 = 1024 * 1024;
const MAX_CHECKSUMS: u64 = 8192;
const AUTO_FRESHNESS: u64 = 15 * 60;
const MANUAL_FRESHNESS: u64 = 60;
const MAX_APK: u64 = 128 * 1024 * 1024;
const ABIS: [&str; 3] = ["arm64-v8a", "armeabi-v7a", "x86_64"];
static PAUSE: AtomicBool = AtomicBool::new(false);
static TRANSFER: Mutex<()> = Mutex::new(());

pub struct LunaRelease {
    pub version: String,
    pub notes: String,
    pub apk_name: String,
    pub size: u32,
    pub digest: String,
}

pub struct LunaUpdateCheck {
    pub release: Option<LunaRelease>,
    pub error: Option<String>,
}

#[derive(Debug)]
pub enum LunaDownloadStatus {
    Ready,
    Paused,
    Network,
    Integrity,
    Storage,
}

#[derive(Clone, Deserialize, Serialize)]
struct Release {
    tag_name: String,
    draft: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
    // Older on-disk metadata predates this field.
    state: Option<String>,
}

impl Asset {
    fn uploaded(&self) -> bool {
        self.state
            .as_deref()
            .is_none_or(|state| state == "uploaded")
    }
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Version([u32; 3], (u8, u32));

impl Version {
    fn parse(value: &str) -> Option<Self> {
        let (core, pre) = value
            .split_once('-')
            .map_or((value, None), |(core, pre)| (core, Some(pre)));
        let mut values = core.split('.').map(version_number);
        let core = [values.next()??, values.next()??, values.next()??];
        if values.next().is_some() {
            return None;
        }
        let stage = if let Some(pre) = pre {
            let (label, sequence) = pre.split_once('.')?;
            let rank = match label {
                "alpha" => 0,
                "beta" => 1,
                "rc" => 2,
                _ => return None,
            };
            (rank, version_number(sequence)?)
        } else {
            (3, 0)
        };
        Some(Self(core, stage))
    }
}

fn version_number(value: &str) -> Option<u32> {
    if value.len() > 1 && value.starts_with('0') || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn allowed_name(version: &str, name: &str) -> bool {
    let Some(rest) = name.strip_prefix("Luna-") else {
        return false;
    };
    let Some(rest) = rest.strip_prefix(version) else {
        return false;
    };
    let Some(abi) = rest.strip_prefix('-').and_then(|s| s.strip_suffix(".apk")) else {
        return false;
    };
    ABIS.contains(&abi)
}

fn asset_url(version: &str, name: &str) -> String {
    format!("{REPO}/releases/download/v{version}/{name}")
}

fn digest_value(value: &str) -> Option<String> {
    (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}

fn select_release(
    releases: Vec<Release>,
    installed: &Version,
    abis: &[String],
) -> Result<Option<LunaRelease>, &'static str> {
    let mut unavailable = None;
    let selected = releases
        .into_iter()
        .filter_map(|release| {
            let version = release.tag_name.strip_prefix('v')?;
            let parsed = Version::parse(version)?;
            if release.draft || &parsed <= installed {
                return None;
            }
            let has_checksums = release.assets.iter().any(|asset| {
                asset.name == "SHA256SUMS.txt"
                    && asset.uploaded()
                    && (1..=MAX_CHECKSUMS).contains(&asset.size)
            });
            let mut has_matching_asset = false;
            let selected = abis
                .iter()
                .filter(|abi| ABIS.contains(&abi.as_str()))
                .find_map(|abi| {
                    let expected = format!("Luna-{version}-{abi}.apk");
                    let apk = release.assets.iter().find(|asset| asset.name == expected)?;
                    has_matching_asset = true;
                    if !apk.uploaded() || !(1..=MAX_APK).contains(&apk.size) {
                        return None;
                    }
                    let digest = apk
                        .digest
                        .as_deref()
                        .and_then(|value| value.strip_prefix("sha256:"))
                        .and_then(digest_value)
                        .or_else(|| has_checksums.then(|| "SHA256SUMS.txt".to_owned()))?;
                    Some((apk, digest))
                });
            let Some((apk, digest)) = selected else {
                if has_matching_asset {
                    unavailable = Some("artifact");
                } else if unavailable.is_none() {
                    unavailable = Some("abi");
                }
                return None;
            };
            Some((
                parsed,
                LunaRelease {
                    version: version.to_owned(),
                    notes: release
                        .body
                        .unwrap_or_default()
                        .chars()
                        .take(16_000)
                        .collect(),
                    apk_name: apk.name.clone(),
                    size: apk.size as u32,
                    digest,
                },
            ))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, release)| release);
    match (selected, unavailable) {
        (None, Some(error)) => Err(error),
        (release, _) => Ok(release),
    }
}

fn github_client(
    slot: &'static OnceLock<Result<reqwest::Client, reqwest::Error>>,
    connect: u64,
    read: u64,
    timeout: u64,
) -> Result<&'static reqwest::Client, &'static str> {
    slot.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent("Luna-Android-Updater")
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(connect))
            .read_timeout(Duration::from_secs(read))
            .timeout(Duration::from_secs(timeout))
            .build()
    })
    .as_ref()
    .map_err(|_| "network")
}

fn update_check_client() -> Result<&'static reqwest::Client, &'static str> {
    static CLIENT: OnceLock<Result<reqwest::Client, reqwest::Error>> = OnceLock::new();
    github_client(&CLIENT, 8, 10, 15)
}

fn client() -> Result<&'static reqwest::Client, &'static str> {
    static CLIENT: OnceLock<Result<reqwest::Client, reqwest::Error>> = OnceLock::new();
    github_client(&CLIENT, 6, 7, 180)
}

#[derive(Deserialize, Serialize)]
struct ReleaseCache {
    releases: Vec<Release>,
    etag: Option<String>,
    checked_at: u64,
    retry_at: u64,
}

#[flutter_rust_bridge::frb(ignore)]
impl Default for ReleaseCache {
    fn default() -> Self {
        Self {
            releases: Vec::new(),
            etag: None,
            checked_at: 0,
            retry_at: 0,
        }
    }
}

fn read_cache(path: &Path) -> ReleaseCache {
    let mut bytes = Vec::new();
    if File::open(path)
        .and_then(|file| file.take(MAX_METADATA).read_to_end(&mut bytes))
        .is_err()
    {
        return ReleaseCache::default();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn write_cache(path: &Path, value: &ReleaseCache) -> io::Result<()> {
    crate::atomic_file::replace(path, &serde_json::to_vec(value)?)
}

fn refresh_releases(
    http: &reqwest::Client,
    url: &str,
    cache_path: &Path,
    now: u64,
    freshness: u64,
) -> Result<Vec<Release>, &'static str> {
    let mut cache = read_cache(cache_path);
    // A successful check can return an empty release list. A cooldown recorded
    // before the first successful check leaves checked_at at zero.
    let has_cached_result = cache.checked_at != 0;
    let age = now.saturating_sub(cache.checked_at);
    if has_cached_result && age < freshness {
        return Ok(cache.releases);
    }
    if cache.retry_at > now {
        // A known result is acceptable for the automatic freshness window.
        // Outside that window, do not announce that the user is up to date.
        return if has_cached_result && age < AUTO_FRESHNESS {
            Ok(cache.releases)
        } else {
            Err("rate_limit")
        };
    }
    let validator = cache
        .etag
        .as_deref()
        .filter(|_| has_cached_result)
        .map(str::to_owned);
    let has_validator = validator.is_some();
    let url = url.to_owned();
    let (status, etag, retry_headers, body) = block_on_http(async move {
        let mut request = http
            .get(&url)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json");
        if let Some(etag) = validator.as_deref() {
            request = request.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        let mut response = request.send().await.map_err(|_| "network")?;
        let status = response.status().as_u16();
        let header_str = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        if matches!(status, 403 | 429) {
            let retry_after = header_str("Retry-After").and_then(|v| v.parse::<u64>().ok());
            let exhausted = header_str("X-RateLimit-Remaining").as_deref() == Some("0");
            let reset = if exhausted {
                header_str("X-RateLimit-Reset").and_then(|v| v.parse::<u64>().ok())
            } else {
                None
            };
            return Ok((status, None, Some((retry_after, exhausted, reset)), None));
        }
        let etag = header_str("ETag");
        let body = if status == 200 {
            Some(
                read_bounded_bytes(&mut response, MAX_METADATA as usize)
                    .await
                    .map_err(|err| if err == "size_limit" { "metadata" } else { "network" })?,
            )
        } else {
            None
        };
        Ok::<_, &'static str>((status, etag, None, body))
    })?;

    if let Some((retry_after, exhausted, reset)) = retry_headers {
        if !exhausted && retry_after.is_none() && status == 403 {
            return Err("network");
        }
        cache.retry_at = reset
            .unwrap_or(now)
            .max(now.saturating_add(retry_after.unwrap_or(MANUAL_FRESHNESS)))
            .min(now.saturating_add(24 * 60 * 60));
        let _ = write_cache(cache_path, &cache);
        return if has_cached_result && age < AUTO_FRESHNESS {
            Ok(cache.releases)
        } else {
            Err("rate_limit")
        };
    }

    match status {
        200 => {
            let bytes = body.ok_or("metadata")?;
            cache.releases = serde_json::from_slice(&bytes).map_err(|_| "metadata")?;
            cache.etag = etag;
        }
        304 if has_validator => {
            if let Some(etag) = etag {
                cache.etag = Some(etag);
            }
        }
        _ => return Err("metadata"),
    }
    cache.checked_at = now;
    cache.retry_at = 0;
    // The fresh response remains usable even if the optional cache cannot be written.
    let _ = write_cache(cache_path, &cache);
    Ok(cache.releases)
}

fn parse_checksum_entry(text: &str, apk_name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == apk_name)
            .then(|| digest_value(hash))
            .flatten()
    })
}

fn is_trusted_asset_redirect(url: &url::Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        )
}

fn is_allowed_asset_entry(url: &url::Url) -> bool {
    is_trusted_asset_redirect(url)
        || (cfg!(test) && url.scheme() == "http" && url.host_str() == Some("127.0.0.1"))
}

async fn send_asset_request_async(
    http: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    offset: u64,
) -> Result<reqwest::Response, LunaDownloadStatus> {
    use LunaDownloadStatus::*;
    let mut url = url::Url::parse(url).map_err(|_| Integrity)?;
    if !is_allowed_asset_entry(&url) {
        return Err(Integrity);
    }
    for _ in 0..4 {
        let mut request = http
            .request(method.clone(), url.as_str())
            .header(reqwest::header::ACCEPT_ENCODING, "identity");
        if offset > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={offset}-"));
        }
        let response = request.send().await.map_err(|_| Network)?;
        match response.status().as_u16() {
            404 | 410 => return Err(Integrity),
            416 if offset > 0 || method == reqwest::Method::GET => return Err(Integrity),
            200 => return Ok(response),
            206 if offset > 0 && method == reqwest::Method::GET => return Ok(response),
            301 | 302 | 303 | 307 | 308 => {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or(Integrity)?;
                url = url.join(location).map_err(|_| Integrity)?;
                if !is_trusted_asset_redirect(&url) {
                    return Err(Integrity);
                }
            }
            _ => return Err(Integrity),
        }
    }
    Err(Integrity)
}

fn probe_asset_size(http: &reqwest::Client, url: &str) -> Result<u64, LunaDownloadStatus> {
    use LunaDownloadStatus::*;
    let url = url.to_owned();
    block_on_http(async move {
        let response = send_asset_request_async(http, reqwest::Method::HEAD, &url, 0).await?;
        let size = response
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|size| (1..=MAX_APK).contains(size))
            .ok_or(Integrity)?;
        Ok(size)
    })
}

fn read_asset_text(
    http: &reqwest::Client,
    url: &str,
    max_bytes: usize,
) -> Result<String, LunaDownloadStatus> {
    let url = url.to_owned();
    block_on_http(async move {
        let mut response = send_asset_request_async(http, reqwest::Method::GET, &url, 0).await?;
        let bytes = read_bounded_bytes(&mut response, max_bytes)
            .await
            .map_err(|err| {
                if err == "size_limit" {
                    LunaDownloadStatus::Integrity
                } else {
                    LunaDownloadStatus::Network
                }
            })?;
        String::from_utf8(bytes).map_err(|_| LunaDownloadStatus::Integrity)
    })
}

fn discover_latest_via_web(
    http: &reqwest::Client,
    repo_base: &str,
    installed: &Version,
    abis: &[String],
) -> Result<Option<Release>, &'static str> {
    let base = url::Url::parse(repo_base).map_err(|_| "metadata")?;
    let latest_url = format!("{}/releases/latest", repo_base.trim_end_matches('/'));
    let (status, location) = block_on_http(async move {
        let response = http
            .head(&latest_url)
            .send()
            .await
            .map_err(|_| "network")?;
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        Ok::<_, &'static str>((response.status().as_u16(), location))
    })?;
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Err("metadata");
    }
    let location = location.ok_or("metadata")?;
    let target = base.join(&location).map_err(|_| "metadata")?;
    if target.scheme() != base.scheme()
        || target.host_str() != base.host_str()
        || target.port_or_known_default() != base.port_or_known_default()
    {
        return Err("metadata");
    }
    let expected_prefix = format!("{}/releases/tag/v", base.path().trim_end_matches('/'));
    let version = target
        .path()
        .strip_prefix(&expected_prefix)
        .filter(|value| !value.is_empty() && !value.contains('/'))
        .ok_or("metadata")?;
    let parsed = Version::parse(version).ok_or("metadata")?;
    if &parsed <= installed {
        return Ok(None);
    }
    let checksums_url = format!(
        "{}/releases/download/v{version}/SHA256SUMS.txt",
        repo_base.trim_end_matches('/')
    );
    let text = read_asset_text(http, &checksums_url, MAX_CHECKSUMS as usize).map_err(|err| {
        if matches!(err, LunaDownloadStatus::Integrity) {
            "metadata"
        } else {
            "network"
        }
    })?;
    let mut matched = None;
    for abi in abis.iter().filter(|abi| ABIS.contains(&abi.as_str())) {
        let apk_name = format!("Luna-{version}-{abi}.apk");
        if let Some(digest) = parse_checksum_entry(&text, &apk_name) {
            matched = Some((apk_name, digest));
            break;
        }
    }
    let (apk_name, digest) = matched.ok_or("artifact")?;
    let apk_url = format!(
        "{}/releases/download/v{version}/{apk_name}",
        repo_base.trim_end_matches('/')
    );
    let size = probe_asset_size(http, &apk_url).map_err(|_| "network")?;
    Ok(Some(Release {
        tag_name: format!("v{version}"),
        draft: false,
        body: None,
        assets: vec![Asset {
            name: apk_name,
            size,
            digest: Some(format!("sha256:{digest}")),
            state: Some("uploaded".to_owned()),
        }],
    }))
}

#[allow(clippy::too_many_arguments, reason = "explicit HTTP, cache and clock inputs for offline tests")]
fn check_with_fallback(
    http: &reqwest::Client,
    api_url: &str,
    repo_base: &str,
    cache_path: &Path,
    installed: &Version,
    abis: &[String],
    now: u64,
    freshness: u64,
) -> Result<Option<LunaRelease>, &'static str> {
    match refresh_releases(http, api_url, cache_path, now, freshness) {
        Ok(releases) => select_release(releases, installed, abis),
        Err("rate_limit") => {
            let discovered = discover_latest_via_web(http, repo_base, installed, abis)
                .map_err(|_| "rate_limit")?;
            let releases: Vec<Release> = discovered.into_iter().collect();
            let mut cache = read_cache(cache_path);
            cache.releases = releases.clone();
            cache.etag = None;
            cache.checked_at = now;
            let _ = write_cache(cache_path, &cache);
            select_release(releases, installed, abis)
        }
        Err(error) => Err(error),
    }
}

pub fn check_luna_update(
    installed_version: String,
    abis: Vec<String>,
    cache_dir: String,
    manual: bool,
) -> LunaUpdateCheck {
    let result = (|| {
        let installed = Version::parse(&installed_version).ok_or("version")?;
        if !abis.iter().any(|abi| ABIS.contains(&abi.as_str())) {
            return Err("abi");
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "clock")?
            .as_secs();
        let cache_path = PathBuf::from(cache_dir).join("release-cache.json");
        let freshness = if manual {
            MANUAL_FRESHNESS
        } else {
            AUTO_FRESHNESS
        };
        check_with_fallback(
            update_check_client()?,
            API,
            REPO,
            &cache_path,
            &installed,
            &abis,
            now,
            freshness,
        )
    })();
    match result {
        Ok(release) => LunaUpdateCheck {
            release,
            error: None,
        },
        Err(error) => LunaUpdateCheck {
            release: None,
            error: Some(error.into()),
        },
    }
}

#[flutter_rust_bridge::frb(sync)]
pub fn pause_luna_download(paused: bool) {
    PAUSE.store(paused, Relaxed);
}

pub fn download_luna_update(release: LunaRelease, cache_dir: String) -> LunaDownloadStatus {
    let Ok(_guard) = TRANSFER.try_lock() else {
        return LunaDownloadStatus::Storage;
    };
    let Ok(http) = client() else {
        return LunaDownloadStatus::Network;
    };
    let folder = PathBuf::from(cache_dir);
    match download(http, &release, &folder) {
        Ok(()) => LunaDownloadStatus::Ready,
        Err(status) => status,
    }
}

fn download(
    http: &reqwest::Client,
    release: &LunaRelease,
    folder: &Path,
) -> Result<(), LunaDownloadStatus> {
    use LunaDownloadStatus::*;
    let size = u64::from(release.size);
    if Version::parse(&release.version).is_none()
        || !allowed_name(&release.version, &release.apk_name)
        || !(1..=MAX_APK).contains(&size)
    {
        return Err(Integrity);
    }
    if PAUSE.load(Relaxed) {
        return Err(Paused);
    }
    let url = asset_url(&release.version, &release.apk_name);
    let expected = if release.digest == "SHA256SUMS.txt" {
        let text = read_asset_text(
            http,
            &asset_url(&release.version, "SHA256SUMS.txt"),
            MAX_CHECKSUMS as usize,
        )?;
        parse_checksum_entry(&text, &release.apk_name)
    } else {
        digest_value(&release.digest)
    }
    .ok_or(Integrity)?;

    fs::create_dir_all(folder).map_err(|_| Storage)?;
    let part = folder.join(format!("{}.part", release.apk_name));
    let ready = folder.join(&release.apk_name);
    // Keep the current partial and verified APK separate. A later version never
    // replaces the pathname already handed to Android's installer.
    for entry in fs::read_dir(folder).map_err(|_| Storage)? {
        let entry = entry.map_err(|_| Storage)?;
        let path = entry.path();
        if path == part || path == ready || !entry.file_type().map_err(|_| Storage)?.is_file() {
            continue;
        }
        let filename = entry.file_name();
        if filename.to_str().is_some_and(|name| {
            name == "update.apk"
                || (name.starts_with("Luna-")
                    && (name.ends_with(".apk") || name.ends_with(".apk.part")))
        }) {
            fs::remove_file(path).map_err(|_| Storage)?;
        }
    }
    download_verified(http, &url, &part, &ready, size, &expected)
}

fn download_verified(
    http: &reqwest::Client,
    url: &str,
    part: &Path,
    ready: &Path,
    size: u64,
    expected: &str,
) -> Result<(), LunaDownloadStatus> {
    use LunaDownloadStatus::*;
    if ready.exists() {
        if verify(ready, size, expected)? {
            return if PAUSE.load(Relaxed) {
                Err(Paused)
            } else {
                Ok(())
            };
        }
        fs::remove_file(ready).map_err(|_| Storage)?;
    }
    let mut offset = match part.metadata() {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(_) => return Err(Storage),
    };
    if offset > size {
        fs::remove_file(part).map_err(|_| Storage)?;
        offset = 0;
    }
    // A bad range or stale prefix can only be recovered with a fresh transfer.
    // Network failures and explicit pauses keep the partial for the next attempt.
    if let Err(error) = fill_and_verify(http, url, part, offset, size, expected) {
        if !matches!(error, Integrity) {
            return Err(error);
        }
        discard_partial(part)?;
        if offset == 0 {
            return Err(Integrity);
        }
        if let Err(error) = fill_and_verify(http, url, part, 0, size, expected) {
            if matches!(error, Integrity) {
                discard_partial(part)?;
            }
            return Err(error);
        }
    }
    if PAUSE.load(Relaxed) {
        return Err(Paused);
    }
    fs::rename(part, ready).map_err(|_| Storage)
}

fn fill_and_verify(
    http: &reqwest::Client,
    url: &str,
    part: &Path,
    offset: u64,
    size: u64,
    expected: &str,
) -> Result<(), LunaDownloadStatus> {
    let digest = if offset < size {
        transfer(http, url, part, offset, size)?
    } else {
        None
    };
    let valid = match digest {
        Some(digest) => digest_matches(digest, expected),
        None => verify(part, size, expected)?,
    };
    if !valid {
        return Err(LunaDownloadStatus::Integrity);
    }
    Ok(())
}

fn discard_partial(part: &Path) -> Result<(), LunaDownloadStatus> {
    match fs::remove_file(part) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(LunaDownloadStatus::Storage),
    }
}

#[cfg(test)]
fn request_asset(
    http: &reqwest::Client,
    url: &str,
    offset: u64,
) -> Result<reqwest::Response, LunaDownloadStatus> {
    let url = url.to_owned();
    block_on_http(send_asset_request_async(
        http,
        reqwest::Method::GET,
        &url,
        offset,
    ))
}

fn transfer(
    http: &reqwest::Client,
    url: &str,
    part: &Path,
    mut offset: u64,
    size: u64,
) -> Result<Option<Digest>, LunaDownloadStatus> {
    use LunaDownloadStatus::*;
    if PAUSE.load(Relaxed) {
        return Err(Paused);
    }
    let mut digest = (offset == 0).then(|| Context::new(&SHA256));
    block_on_http(async move {
        let mut response =
            send_asset_request_async(http, reqwest::Method::GET, url, offset).await?;
        match response.status().as_u16() {
            200 => offset = 0,
            206 if offset > 0 => {
                let expected = format!("bytes {offset}-{}/{size}", size - 1);
                let header = response
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok());
                if header != Some(expected.as_str()) {
                    return Err(Integrity);
                }
            }
            _ => return Err(Integrity),
        }
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(offset == 0)
            .append(offset > 0)
            .open(part)
            .map_err(|_| Storage)?;
        loop {
            if PAUSE.load(Relaxed) {
                return Err(Paused);
            }
            let Some(chunk) = response.chunk().await.map_err(|_| Network)? else {
                break;
            };
            offset += chunk.len() as u64;
            if offset > size {
                return Err(Integrity);
            }
            file.write_all(&chunk).map_err(|_| Storage)?;
            if let Some(digest) = &mut digest {
                digest.update(&chunk);
            }
        }
        if offset != size {
            return Err(Network);
        }
        if digest.is_some() && file.metadata().map_err(|_| Storage)?.len() != size {
            return Err(Integrity);
        }
        file.sync_all().map_err(|_| Storage)?;
        Ok(digest.map(Context::finish))
    })
}

fn decode_sha256_hex(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (slot, pair) in out.iter_mut().zip(bytes.as_chunks::<2>().0) {
        let hi = match pair[0] {
            b'0'..=b'9' => pair[0] - b'0',
            b'a'..=b'f' => pair[0] - b'a' + 10,
            b'A'..=b'F' => pair[0] - b'A' + 10,
            _ => return None,
        };
        let lo = match pair[1] {
            b'0'..=b'9' => pair[1] - b'0',
            b'a'..=b'f' => pair[1] - b'a' + 10,
            b'A'..=b'F' => pair[1] - b'A' + 10,
            _ => return None,
        };
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

fn verify(path: &Path, size: u64, expected: &str) -> Result<bool, LunaDownloadStatus> {
    let Some(expected_bytes) = decode_sha256_hex(expected) else {
        return Ok(false);
    };
    let mut file = File::open(path).map_err(|_| LunaDownloadStatus::Storage)?;
    if file
        .metadata()
        .map_err(|_| LunaDownloadStatus::Storage)?
        .len()
        != size
    {
        return Ok(false);
    }
    let mut digest = Context::new(&SHA256);
    let mut buf = [0; 64 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(read) => digest.update(&buf[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(LunaDownloadStatus::Storage),
        }
    }
    Ok(digest.finish().as_ref() == expected_bytes)
}

fn digest_matches(digest: Digest, expected: &str) -> bool {
    decode_sha256_hex(expected).is_some_and(|bytes| digest.as_ref() == bytes)
}

#[cfg(test)]
#[cfg_attr(frb_expand, flutter_rust_bridge::frb(ignore))]
mod tests;
