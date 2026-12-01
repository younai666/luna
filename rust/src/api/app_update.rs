//! Public Luna release discovery and resumable, integrity-checked APK transfer.
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

#[derive(Deserialize, Serialize)]
struct Release {
    tag_name: String,
    draft: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize, Serialize)]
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
    ABIS.iter()
        .any(|abi| name == format!("Luna-{version}-{abi}.apk"))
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

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent("Luna-Android-Updater")
        .redirects(0)
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(7))
        .timeout_write(Duration::from_secs(7))
        .build()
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
    http: &ureq::Agent,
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
    let mut request = http
        .get(url)
        .timeout(Duration::from_secs(10))
        .set("Accept", "application/vnd.github+json");
    let validator = cache.etag.as_deref().filter(|_| has_cached_result);
    if let Some(etag) = validator {
        request = request.set("If-None-Match", etag);
    }
    let response = match request.call() {
        Ok(response) => response,
        Err(ureq::Error::Status(status @ (403 | 429), response)) => {
            let retry_after: Option<u64> = response
                .header("Retry-After")
                .and_then(|value| value.parse().ok());
            let remaining = response.header("X-RateLimit-Remaining");
            let exhausted = remaining == Some("0");
            if !exhausted && retry_after.is_none() && status == 403 {
                return Err("network");
            }
            let reset = if exhausted {
                response
                    .header("X-RateLimit-Reset")
                    .and_then(|value| value.parse::<u64>().ok())
            } else {
                None
            };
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
        Err(_) => return Err("network"),
    };
    match response.status() {
        200 => {
            let etag = response.header("ETag").map(str::to_owned);
            let mut bytes = Vec::new();
            response
                .into_reader()
                .take(MAX_METADATA + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| "network")?;
            if bytes.len() as u64 > MAX_METADATA {
                return Err("metadata");
            }
            cache.releases = serde_json::from_slice(&bytes).map_err(|_| "metadata")?;
            cache.etag = etag;
        }
        304 if validator.is_some() => {
            if let Some(etag) = response.header("ETag") {
                cache.etag = Some(etag.to_owned());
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

fn probe_asset_size(http: &ureq::Agent, url: &str) -> Result<u64, LunaDownloadStatus> {
    use LunaDownloadStatus::*;
    let mut url = url::Url::parse(url).map_err(|_| Integrity)?;
    for _ in 0..4 {
        let response = match http.head(url.as_str()).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(404 | 410, _)) => return Err(Integrity),
            Err(_) => return Err(Network),
        };
        match response.status() {
            200 => {
                let size = response
                    .header("Content-Length")
                    .and_then(|value| value.parse::<u64>().ok())
                    .filter(|size| (1..=MAX_APK).contains(size))
                    .ok_or(Integrity)?;
                return Ok(size);
            }
            301 | 302 | 303 | 307 | 308 => {
                let location = response.header("Location").ok_or(Integrity)?;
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

fn discover_latest_via_web(
    http: &ureq::Agent,
    repo_base: &str,
    installed: &Version,
    abis: &[String],
) -> Result<Option<Release>, &'static str> {
    let base = url::Url::parse(repo_base).map_err(|_| "metadata")?;
    let latest_url = format!("{}/releases/latest", repo_base.trim_end_matches('/'));
    let response = http
        .head(&latest_url)
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|_| "network")?;
    if !matches!(response.status(), 301 | 302 | 303 | 307 | 308) {
        return Err("metadata");
    }
    let location = response.header("Location").ok_or("metadata")?;
    let target = base.join(location).map_err(|_| "metadata")?;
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
    let mut text = String::new();
    request_asset(http, &checksums_url, 0)
        .map_err(|_| "network")?
        .into_reader()
        .take(MAX_CHECKSUMS + 1)
        .read_to_string(&mut text)
        .map_err(|_| "network")?;
    if text.len() as u64 > MAX_CHECKSUMS {
        return Err("metadata");
    }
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

fn check_with_fallback(
    http: &ureq::Agent,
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
            cache.releases = serde_json::from_slice(
                &serde_json::to_vec(&releases).unwrap_or_else(|_| b"[]".to_vec()),
            )
            .unwrap_or_default();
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
            &agent(),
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
    let folder = PathBuf::from(cache_dir);
    match download(&agent(), &release, &folder) {
        Ok(()) => LunaDownloadStatus::Ready,
        Err(status) => status,
    }
}

fn download(
    http: &ureq::Agent,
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
        let mut text = String::new();
        request_asset(http, &asset_url(&release.version, "SHA256SUMS.txt"), 0)?
            .into_reader()
            .take(MAX_CHECKSUMS + 1)
            .read_to_string(&mut text)
            .map_err(|error| {
                if error.kind() == io::ErrorKind::InvalidData {
                    Integrity
                } else {
                    Network
                }
            })?;
        if text.len() as u64 > MAX_CHECKSUMS {
            return Err(Integrity);
        }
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
    http: &ureq::Agent,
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
    http: &ureq::Agent,
    url: &str,
    part: &Path,
    offset: u64,
    size: u64,
    expected: &str,
) -> Result<(), LunaDownloadStatus> {
    if offset < size {
        transfer(http, url, part, offset, size)?;
    }
    if !verify(part, size, expected)? {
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

fn request_asset(
    http: &ureq::Agent,
    url: &str,
    offset: u64,
) -> Result<ureq::Response, LunaDownloadStatus> {
    use LunaDownloadStatus::*;
    let mut url = url::Url::parse(url).map_err(|_| Integrity)?;
    for _ in 0..4 {
        let mut request = http.get(url.as_str()).set("Accept-Encoding", "identity");
        if offset > 0 {
            request = request.set("Range", &format!("bytes={offset}-"));
        }
        let response = match request.call() {
            Ok(response) => response,
            Err(ureq::Error::Status(404 | 410 | 416, _)) => return Err(Integrity),
            Err(_) => return Err(Network),
        };
        match response.status() {
            200 => return Ok(response),
            206 if offset > 0 => return Ok(response),
            301 | 302 | 303 | 307 | 308 => {
                let location = response.header("Location").ok_or(Integrity)?;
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

fn transfer(
    http: &ureq::Agent,
    url: &str,
    part: &Path,
    mut offset: u64,
    size: u64,
) -> Result<(), LunaDownloadStatus> {
    use LunaDownloadStatus::*;
    if PAUSE.load(Relaxed) {
        return Err(Paused);
    }
    let response = request_asset(http, url, offset)?;
    match response.status() {
        200 => offset = 0,
        206 if offset > 0 => {
            let expected = format!("bytes {offset}-{}/{size}", size - 1);
            if response.header("Content-Range") != Some(expected.as_str()) {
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
    let mut reader = response.into_reader();
    let mut buf = [0; 64 * 1024];
    loop {
        if PAUSE.load(Relaxed) {
            return Err(Paused);
        }
        let read = reader.read(&mut buf).map_err(|_| Network)?;
        if read == 0 {
            break;
        }
        offset += read as u64;
        if offset > size {
            return Err(Integrity);
        }
        file.write_all(&buf[..read]).map_err(|_| Storage)?;
    }
    match offset.cmp(&size) {
        Ordering::Equal => file.sync_all().map_err(|_| Storage),
        _ => Err(Network),
    }
}

fn verify(path: &Path, size: u64, expected: &str) -> Result<bool, LunaDownloadStatus> {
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
    let actual = digest
        .finish()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(actual == expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;

    const HELLO_SHA256: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[test]
    fn selects_newest_installable_release_including_beta() {
        let releases = serde_json::from_str(r#"[
          {"tag_name":"v2.0.0","draft":true,"body":null,"assets":[{"name":"Luna-2.0.0-x86_64.apk","size":100}]},
          {"tag_name":"v1.0.0","draft":false,"body":null,"assets":[{"name":"Luna-1.0.0-arm64-v8a.apk","size":100}]},
          {"tag_name":"v1.0.0-beta.2","draft":false,"body":null,"assets":[{"name":"Luna-1.0.0-beta.2-x86_64.apk","size":100}]},
          {"tag_name":"v1.0.0-beta.11","draft":false,"body":"New","assets":[{"name":"Luna-1.0.0-beta.11-x86_64.apk","size":101},{"name":"SHA256SUMS.txt","size":64}]}
        ]"#).unwrap();
        let release = select_release(
            releases,
            &Version::parse("1.0.0-beta.1").unwrap(),
            &["x86_64".into()],
        )
        .unwrap()
        .unwrap();
        assert_eq!(release.version, "1.0.0-beta.11");
        assert_eq!(release.digest, "SHA256SUMS.txt");
        assert!(Version::parse("1.0.0") > Version::parse("1.0.0-rc.7"));
        assert!(!allowed_name("1.0.0", "../Luna-1.0.0-x86_64.apk"));
    }

    #[test]
    fn selects_first_compatible_abi_with_integrity_metadata() {
        let digest = format!("sha256:{HELLO_SHA256}");
        let assets = serde_json::json!([{
            "name": "Luna-1.0.0-x86_64.apk",
            "size": 5,
            "state": "starter",
            "digest": digest
        }, {
            "name": "Luna-1.0.0-arm64-v8a.apk",
            "size": 5,
            "state": "uploaded"
        }, {
            "name": "Luna-1.0.0-armeabi-v7a.apk",
            "size": 5,
            "state": "uploaded",
            "digest": digest
        }]);
        let payload = serde_json::json!([{
            "tag_name": "v1.0.0",
            "draft": false,
            "body": null,
            "assets": assets
        }]);
        let installed = Version::parse("1.0.0-beta.2").unwrap();
        let select = |abis: &[&str]| {
            let abis: Vec<String> = abis.iter().map(|value| (*value).to_owned()).collect();
            select_release(
                serde_json::from_value(payload.clone()).unwrap(),
                &installed,
                &abis,
            )
        };
        assert_eq!(select(&["x86_64", "arm64-v8a"]).err(), Some("artifact"));
        assert_eq!(select(&["unsupported"]).err(), Some("abi"));
        let fallback = select(&["x86_64", "arm64-v8a", "armeabi-v7a"])
            .unwrap()
            .unwrap();
        assert_eq!(fallback.apk_name, "Luna-1.0.0-armeabi-v7a.apk");
        assert_eq!(fallback.digest, HELLO_SHA256);
    }

    fn serve(
        listener: TcpListener,
        resource: &'static str,
        header: &'static str,
        responses: Vec<(Option<&'static str>, &'static str)>,
    ) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            for (expected_header, response) in responses {
                let (mut connection, _) = listener.accept().unwrap();
                connection
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&connection);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line, format!("GET {resource} HTTP/1.1\r\n"));
                let mut received_header = None;
                loop {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case(header) {
                            received_header = Some(value.trim().to_owned());
                        }
                    }
                }
                assert_eq!(received_header.as_deref(), expected_header);
                connection.write_all(response.as_bytes()).unwrap();
            }
        })
    }

    #[test]
    fn revalidates_cached_releases_with_etag_and_304() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/releases");
        let path = std::env::temp_dir().join(format!(
            "luna-update-etag-{}-{}.json",
            std::process::id(),
            addr.port()
        ));
        let server = serve(
            listener,
            "/releases",
            "If-None-Match",
            vec![
                (
                    None,
                    "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n",
                ),
                (
                    None,
                    concat!(
                        "HTTP/1.1 200 OK\r\nETag: W/\"empty\"\r\n",
                        "Content-Length: 2\r\nConnection: close\r\n\r\n[]"
                    ),
                ),
                (
                    Some("W/\"empty\""),
                    "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n",
                ),
            ],
        );
        let http = agent();
        let now = 10_000;
        assert_eq!(
            refresh_releases(&http, &url, &path, now - 1, MANUAL_FRESHNESS).err(),
            Some("metadata")
        );
        let revalidated_at = now + MANUAL_FRESHNESS;
        for check_at in [now, revalidated_at - 1, revalidated_at] {
            assert!(
                refresh_releases(&http, &url, &path, check_at, MANUAL_FRESHNESS)
                    .unwrap()
                    .is_empty()
            );
        }
        assert_eq!(read_cache(&path).checked_at, revalidated_at);
        server.join().unwrap();
        assert!(
            refresh_releases(&http, &url, &path, revalidated_at + 1, MANUAL_FRESHNESS)
                .unwrap()
                .is_empty()
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn rate_limit_suppresses_requests_until_reset() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/releases");
        let path = std::env::temp_dir().join(format!(
            "luna-update-cooldown-{}-{}.json",
            std::process::id(),
            addr.port()
        ));
        let server = serve(
            listener,
            "/releases",
            "If-None-Match",
            vec![
                (
                    None,
                    concat!(
                        "HTTP/1.1 403 Forbidden\r\nX-RateLimit-Remaining: 0\r\n",
                        "X-RateLimit-Reset: 10240\r\nRetry-After: 120\r\n",
                        "Content-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                ),
                (
                    None,
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]",
                ),
            ],
        );
        for check_at in [10_000, 10_001, 10_239] {
            // A fresh agent on every check also verifies that the cooldown survives on disk.
            assert_eq!(
                refresh_releases(&agent(), &url, &path, check_at, MANUAL_FRESHNESS).err(),
                Some("rate_limit")
            );
            assert_eq!(read_cache(&path).retry_at, 10_240);
        }
        assert!(refresh_releases(&agent(), &url, &path, 10_240, MANUAL_FRESHNESS).is_ok());
        assert_eq!(read_cache(&path).retry_at, 0);
        server.join().unwrap();
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn resumes_a_partial_response_and_verifies_sha256() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/local-test.apk");
        let server = serve(
            listener,
            "/local-test.apk",
            "Range",
            vec![(
                Some("bytes=2-"),
                concat!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 2-4/5\r\n",
                    "Content-Length: 3\r\nConnection: close\r\n\r\nllo",
                ),
            )],
        );
        let path = std::env::temp_dir().join(format!(
            "luna-update-range-{}-{}.part",
            std::process::id(),
            addr.port()
        ));
        fs::write(&path, b"he").unwrap();
        assert!(transfer(&agent(), &url, &path, 2, 5).is_ok());
        server.join().unwrap();
        assert!(verify(&path, 5, HELLO_SHA256).unwrap());
        assert!(!verify(&path, 5, &"0".repeat(64)).unwrap());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn interrupted_download_keeps_partial_and_restarts_a_rejected_range() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/local.apk");
        let server = serve(
            listener,
            "/local.apk",
            "Range",
            vec![
                (None, "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhe"),
                (Some("bytes=2-"), "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                (None, "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nworld"),
                (None, "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello"),
            ],
        );
        let ready = std::env::temp_dir().join(format!(
            "luna-range-restart-{}-{}.apk",
            std::process::id(),
            addr.port()
        ));
        let part = ready.with_extension("apk.part");
        let download = || download_verified(&agent(), &url, &part, &ready, 5, HELLO_SHA256);
        assert!(matches!(download(), Err(LunaDownloadStatus::Network)));
        assert_eq!(fs::read(&part).unwrap(), b"he");
        assert!(!ready.exists());
        assert!(matches!(download(), Err(LunaDownloadStatus::Integrity)));
        assert!(!part.exists());
        assert!(!ready.exists());
        assert!(download().is_ok());
        assert_eq!(fs::read(&ready).unwrap(), b"hello");
        assert!(!part.exists());
        server.join().unwrap();
        fs::remove_file(ready).unwrap();
    }

    #[test]
    fn refuses_asset_redirect_to_untrusted_url() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/redirect", listener.local_addr().unwrap());
        let server = serve(
            listener,
            "/redirect",
            "Range",
            vec![(
                None,
                concat!(
                    "HTTP/1.1 302 Found\r\nLocation: https://untrusted.invalid/not-luna.apk\r\n",
                    "Content-Length: 0\r\nConnection: close\r\n\r\n",
                ),
            )],
        );
        assert!(matches!(
            request_asset(&agent(), &url, 0),
            Err(LunaDownloadStatus::Integrity)
        ));
        server.join().unwrap();
    }

    #[test]
    fn web_fallback_discovers_release_when_api_is_rate_limited() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let api_url = format!("http://{addr}/api/releases");
        let repo_base = format!("http://{addr}/younai666/luna");
        let path = std::env::temp_dir().join(format!(
            "luna-update-fallback-{}-{}.json",
            std::process::id(),
            addr.port()
        ));
        let checksum_body = format!("{HELLO_SHA256}  Luna-1.0.1-beta.5-arm64-v8a.apk\n");
        let server = thread::spawn(move || {
            for _ in 0..5 {
                let (mut conn, _) = listener.accept().unwrap();
                conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(&conn);
                let mut req_line = String::new();
                reader.read_line(&mut req_line).unwrap();
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap() == 0 || h == "\r\n" {
                        break;
                    }
                }
                let resp = if req_line.starts_with("GET /api/releases ") {
                    concat!(
                        "HTTP/1.1 403 Forbidden\r\nX-RateLimit-Remaining: 0\r\n",
                        "X-RateLimit-Reset: 20000\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .to_owned()
                } else if req_line.starts_with("HEAD /younai666/luna/releases/latest ") {
                    concat!(
                        "HTTP/1.1 302 Found\r\nLocation: /younai666/luna/releases/tag/v1.0.1-beta.5\r\n",
                        "Content-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .to_owned()
                } else if req_line.starts_with(
                    "GET /younai666/luna/releases/download/v1.0.1-beta.5/SHA256SUMS.txt ",
                ) {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        checksum_body.len(),
                        checksum_body
                    )
                } else if req_line.starts_with(
                    "HEAD /younai666/luna/releases/download/v1.0.1-beta.5/Luna-1.0.1-beta.5-arm64-v8a.apk ",
                ) {
                    "HTTP/1.1 200 OK\r\nContent-Length: 11275197\r\nConnection: close\r\n\r\n"
                        .to_owned()
                } else {
                    panic!("unexpected request: {req_line}");
                };
                conn.write_all(resp.as_bytes()).unwrap();
            }
        });

        let found = check_with_fallback(
            &agent(),
            &api_url,
            &repo_base,
            &path,
            &Version::parse("1.0.1-beta.4").unwrap(),
            &["arm64-v8a".into()],
            10_000,
            MANUAL_FRESHNESS,
        )
        .unwrap()
        .unwrap();
        assert_eq!(found.version, "1.0.1-beta.5");
        assert_eq!(found.apk_name, "Luna-1.0.1-beta.5-arm64-v8a.apk");
        assert_eq!(found.size, 11_275_197);
        assert_eq!(found.digest, HELLO_SHA256);

        // Already up-to-date device should see Ok(None) even when API is still cooling down.
        let up_to_date = check_with_fallback(
            &agent(),
            &api_url,
            &repo_base,
            &path,
            &Version::parse("1.0.1-beta.5").unwrap(),
            &["arm64-v8a".into()],
            11_000,
            MANUAL_FRESHNESS,
        )
        .unwrap();
        assert!(up_to_date.is_none());

        server.join().unwrap();
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn web_fallback_rejects_untrusted_redirect_host() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let repo_base = format!("http://{addr}/younai666/luna");
        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&conn);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                line.clear();
            }
            conn.write_all(
                concat!(
                    "HTTP/1.1 302 Found\r\nLocation: https://evil.invalid/younai666/luna/releases/tag/v9.9.9\r\n",
                    "Content-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();
        });
        assert_eq!(
            discover_latest_via_web(
                &agent(),
                &repo_base,
                &Version::parse("1.0.1-beta.4").unwrap(),
                &["arm64-v8a".into()],
            )
            .err(),
            Some("metadata")
        );
        server.join().unwrap();
    }
}
