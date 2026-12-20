//! Background auto-updater backed by GitHub Releases (`furbyhaxx/openaudible-app`).
//!
//! Checks GitHub Releases while idle (after startup and periodically thereafter), stages the
//! platform's release artifact into the app cache directory on a worker thread, and applies it:
//! - Desktop (Linux/macOS): atomically swaps the running executable on app close (`on_close`) in
//!   automatic mode, or on demand from Settings or the home banner in either mode.
//! - Android: stages the `.apk` into the cache directory and launches Android's package installer
//!   (`hobel::android::install_apk`) only when the user taps "Update"; closing the app never
//!   installs. The user can also skip that version. Only an exact-ABI or `universal` APK is taken.

#[cfg(not(target_arch = "wasm32"))]
mod endpoint;

use serde::{Deserialize, Serialize};

pub const DEFAULT_GITHUB_REPO: &str = "furbyhaxx/openaudible-app";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Minimal pure-Rust SHA-256 (FIPS 180-4) for verifying staged release artifacts without adding
/// external crypto crate dependencies.
#[cfg(not(target_arch = "wasm32"))]
struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bits: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0; 64],
            buf_len: 0,
            total_bits: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(Self::K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.state, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().unwrap();
            Self::compress(&mut self.state, block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let bit_len = self.total_bits;
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            let block = self.buf;
            Self::compress(&mut self.state, &block);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        Self::compress(&mut self.state, &block);

        let mut out = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write;
            let _ = write!(&mut out, "{word:08x}");
        }
        out
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    use std::io::Read;
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("Could not open staged update: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Could not read staged update: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

/// Initial idle delay before the first automatic update check (seconds).
pub const INITIAL_CHECK_DELAY_SECS: f64 = 12.0;
/// Periodic interval between automatic background checks while the app stays open (seconds).
pub const CHECK_INTERVAL_SECS: f64 = 6.0 * 60.0 * 60.0;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag: String,
    pub notes: String,
    pub html_url: String,
    pub asset_name: String,
    pub download_url: String,
    pub asset_size: u64,
    pub sha256: Option<String>,
}

/// Result of comparing the latest published release with the running version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseCheck {
    /// Nothing newer than the running version is published.
    UpToDate,
    /// A newer release exists but ships no build for this platform and architecture.
    NoCompatibleBuild { version: String },
    /// A newer release with a build for this device.
    Available(ReleaseInfo),
}

impl ReleaseCheck {
    /// The available release, if any.
    pub fn into_release(self) -> Option<ReleaseInfo> {
        match self {
            Self::Available(release) => Some(release),
            _ => None,
        }
    }
}

/// Outcome of the latest update check. A downloaded update is tracked separately in
/// [`UpdaterState::staged`] so a later failed check cannot hide it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    NoCompatibleBuild {
        version: String,
    },
    Downloading {
        version: String,
    },
    Installed {
        version: String,
    },
    Error(String),
}

/// A downloaded, verified update waiting for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedUpdate {
    pub release: ReleaseInfo,
    pub path: String,
    /// Android is waiting for the user to allow installing from this app.
    pub permission_needed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct UpdaterState {
    pub enabled: bool,
    pub status: UpdateStatus,
    pub staged: Option<StagedUpdate>,
    pub next_check_at: Option<f64>,
    pub applied_on_close: bool,
    /// Release the user chose to skip; automatic checks ignore it until a newer one ships.
    pub skipped_version: Option<String>,
}

impl UpdaterState {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }

    pub fn ready_release(&self) -> Option<(&ReleaseInfo, &str)> {
        self.staged
            .as_ref()
            .map(|staged| (&staged.release, staged.path.as_str()))
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.status,
            UpdateStatus::Checking | UpdateStatus::Downloading { .. }
        )
    }
}

/// What the app does with a downloaded update, which decides the wording the user sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallMode {
    /// Only an explicit Update tap installs (Android, where the system installer always asks).
    ExplicitOnly,
    /// Automatic mode on desktop: also installed when the app closes.
    OnClose,
    /// Manual mode on desktop: installed only from Update, never on close.
    Manual,
}

/// Whether this build may swap in a staged update when the app closes.
pub const fn close_install_supported() -> bool {
    cfg!(not(any(target_os = "android", target_arch = "wasm32")))
}

impl InstallMode {
    /// Mode for the automatic-update setting on this build.
    pub fn current(auto_enabled: bool) -> Self {
        Self::resolve(auto_enabled, close_install_supported())
    }

    pub fn resolve(auto_enabled: bool, close_install_supported: bool) -> Self {
        match (close_install_supported, auto_enabled) {
            (false, _) => Self::ExplicitOnly,
            (true, true) => Self::OnClose,
            (true, false) => Self::Manual,
        }
    }
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

/// Parses a `vX.Y.Z` or `X.Y.Z` semantic version string (ignoring any `-pre`/`+build` suffix).
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

/// Returns `true` when `candidate` is strictly newer than `current`.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    match (parse_semver(candidate), parse_semver(current)) {
        (Some(cand), Some(cur)) => cand > cur,
        _ => false,
    }
}

/// Exact-ABI asset name suffixes on Android. Anything else is accepted only when labelled
/// `universal`, never by a generic `.apk` suffix.
fn expected_android_suffix(arch: &str) -> Option<&'static str> {
    match arch {
        "aarch64" => Some("arm64-v8a.apk"),
        "x86_64" => Some("x86_64.apk"),
        _ => None,
    }
}

/// Expected desktop asset name fragments for the current target OS and architecture.
pub fn expected_asset_patterns(os: &str, arch: &str) -> &'static [&'static str] {
    match (os, arch) {
        ("linux", "x86_64") => &["linux-x86_64", "x86_64-unknown-linux-gnu"],
        ("linux", "aarch64") => &["linux-aarch64", "aarch64-unknown-linux-gnu"],
        ("macos", "aarch64") => &["macos-aarch64", "darwin-aarch64", "aarch64-apple-darwin"],
        ("macos", "x86_64") => &["macos-x86_64", "darwin-x86_64", "x86_64-apple-darwin"],
        ("windows", "x86_64") => &["windows-x86_64.exe", "x86_64-pc-windows"],
        _ => &[],
    }
}

fn is_metadata_asset(lower: &str) -> bool {
    lower.ends_with(".sha256") || lower.ends_with(".sig") || lower.ends_with(".asc")
}

/// Whether an asset's kind can run on `os` at all: APKs only on Android, never elsewhere.
fn asset_matches_platform(name: &str, os: &str) -> bool {
    let apk = name.to_ascii_lowercase().ends_with(".apk");
    apk == (os == "android")
}

fn select_asset<'a>(assets: &'a [GhAsset], os: &str, arch: &str) -> Option<&'a GhAsset> {
    let candidates = || {
        assets.iter().filter(|a| {
            !is_metadata_asset(&a.name.to_ascii_lowercase()) && asset_matches_platform(&a.name, os)
        })
    };
    if os == "android" {
        if let Some(suffix) = expected_android_suffix(arch)
            && let Some(asset) =
                candidates().find(|a| a.name.to_ascii_lowercase().ends_with(suffix))
        {
            return Some(asset);
        }
        return candidates().find(|a| a.name.to_ascii_lowercase().contains("universal"));
    }
    for pat in expected_asset_patterns(os, arch) {
        if let Some(asset) = candidates().find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.ends_with(pat) || lower.contains(pat)
        }) {
            return Some(asset);
        }
    }
    None
}

fn extract_sha256(digest: Option<&str>, body: &str, asset_name: &str) -> Option<String> {
    if let Some(d) = digest {
        let hex = d.strip_prefix("sha256:").unwrap_or(d).trim();
        if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hex.to_ascii_lowercase());
        }
    }
    for line in body.lines() {
        if !line.contains(asset_name) {
            continue;
        }
        for token in line.split_whitespace() {
            let clean = token.trim_matches(|c: char| !c.is_ascii_hexdigit());
            if clean.len() == 64 && clean.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Some(clean.to_ascii_lowercase());
            }
        }
    }
    None
}

pub fn parse_release_json(
    json: &str,
    current_version: &str,
    os: &str,
    arch: &str,
) -> Result<ReleaseCheck, String> {
    let rel: GhRelease =
        serde_json::from_str(json).map_err(|e| format!("invalid GitHub release payload: {e}"))?;
    if rel.draft || rel.prerelease {
        return Ok(ReleaseCheck::UpToDate);
    }
    let version = rel
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_owned();
    if !is_newer_version(&version, current_version) {
        return Ok(ReleaseCheck::UpToDate);
    }
    let Some(asset) = select_asset(&rel.assets, os, arch) else {
        return Ok(ReleaseCheck::NoCompatibleBuild { version });
    };
    let notes = rel.body.unwrap_or_default();
    let sha256 = extract_sha256(asset.digest.as_deref(), &notes, &asset.name);
    Ok(ReleaseCheck::Available(ReleaseInfo {
        version,
        tag: rel.tag_name,
        notes,
        html_url: rel.html_url,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        asset_size: asset.size,
        sha256,
    }))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn check_latest_release(current_version: &str) -> Result<ReleaseCheck, String> {
    let endpoint = endpoint::resolve()?;
    let mut resp = ureq::get(&endpoint.url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", &format!("OpenAudible/{current_version}"))
        .call()
        .map_err(|e| format!("Update check failed: {e}"))?;
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("Failed reading release metadata: {e}"))?;
    let check = parse_release_json(
        &body,
        current_version,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )?;
    if let ReleaseCheck::Available(release) = &check {
        endpoint.check_download_url(&release.download_url)?;
    }
    Ok(check)
}

#[cfg(target_arch = "wasm32")]
pub fn check_latest_release(_current_version: &str) -> Result<ReleaseCheck, String> {
    Ok(ReleaseCheck::UpToDate)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn update_cache_dir() -> Result<std::path::PathBuf, String> {
    let dir = hobel::dirs::AppDirs::new(crate::sources::STORAGE_APP_ID)
        .map(|dirs| dirs.cache().join("updates"))
        .ok_or_else(|| "Cache directory is unavailable for updates.".to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create update cache dir: {e}"))?;
    Ok(dir)
}

#[cfg(not(target_arch = "wasm32"))]
const STAGED_RECORD: &str = "staged.json";

/// Metadata saved beside a staged artifact so a restart can offer it again without a network check.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Serialize, Deserialize)]
struct StagedRecord {
    release: ReleaseInfo,
    file: String,
}

#[cfg(not(target_arch = "wasm32"))]
fn write_staged_record(
    dir: &std::path::Path,
    release: &ReleaseInfo,
    staged: &std::path::Path,
) -> Result<(), String> {
    let file = staged
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Staged update has no file name.".to_string())?
        .to_owned();
    let json = serde_json::to_vec(&StagedRecord {
        release: release.clone(),
        file,
    })
    .map_err(|e| format!("Could not encode staged update record: {e}"))?;
    let tmp = dir.join(format!("{STAGED_RECORD}.tmp"));
    std::fs::write(&tmp, json).map_err(|e| format!("Could not save staged update record: {e}"))?;
    std::fs::rename(&tmp, dir.join(STAGED_RECORD))
        .map_err(|e| format!("Could not save staged update record: {e}"))
}

/// Returns the staged release saved in `dir` when its file is intact, matches this platform and is
/// still newer than `current_version`.
#[cfg(not(target_arch = "wasm32"))]
fn read_staged_record(
    dir: &std::path::Path,
    current_version: &str,
) -> Option<(ReleaseInfo, std::path::PathBuf)> {
    let record: StagedRecord =
        serde_json::from_slice(&std::fs::read(dir.join(STAGED_RECORD)).ok()?).ok()?;
    let name = std::path::Path::new(&record.file);
    if name.file_name() != Some(name.as_os_str()) {
        return None;
    }
    let path = dir.join(name);
    let release = record.release;
    if !is_newer_version(&release.version, current_version)
        || !asset_matches_platform(&release.asset_name, std::env::consts::OS)
        || !staged_file_is_valid(&path, &release)
    {
        return None;
    }
    Some((release, path))
}

/// Loads the update staged by an earlier run, if it is still valid.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_staged_update() -> Option<(ReleaseInfo, String)> {
    let dir = update_cache_dir().ok()?;
    let (release, path) = read_staged_record(&dir, CURRENT_VERSION)?;
    Some((release, path.to_string_lossy().into_owned()))
}

/// Deletes a staged artifact and, when it belongs to that artifact, the record saved beside it.
#[cfg(not(target_arch = "wasm32"))]
pub fn discard_staged(staged_path: &str) {
    let staged = std::path::Path::new(staged_path);
    let _ = std::fs::remove_file(staged);
    let Some(dir) = staged.parent() else {
        return;
    };
    let record = dir.join(STAGED_RECORD);
    let owned = std::fs::read(&record)
        .ok()
        .and_then(|raw| serde_json::from_slice::<StagedRecord>(&raw).ok())
        .is_some_and(|rec| {
            staged
                .file_name()
                .is_some_and(|name| rec.file.as_str() == name)
        });
    if owned {
        let _ = std::fs::remove_file(record);
    }
}

#[cfg(target_arch = "wasm32")]
pub fn discard_staged(_staged_path: &str) {}

#[cfg(not(target_arch = "wasm32"))]
fn staged_file_is_valid(path: &std::path::Path, release: &ReleaseInfo) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    meta.is_file()
        && (release.asset_size == 0 || meta.len() == release.asset_size)
        && verify_artifact_magic(path, &release.asset_name)
        && match release.sha256.as_deref() {
            Some(expected) => sha256_file(path)
                .map(|actual| actual.eq_ignore_ascii_case(expected))
                .unwrap_or(false),
            None => true,
        }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn download_and_stage(release: &ReleaseInfo) -> Result<std::path::PathBuf, String> {
    use std::io::Read;

    endpoint::resolve()?.check_download_url(&release.download_url)?;
    let dir = update_cache_dir()?;
    let safe_name: String = release
        .asset_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let final_path = dir.join(format!("{}-{}", release.version, safe_name));
    if final_path.is_file() {
        if staged_file_is_valid(&final_path, release) {
            write_staged_record(&dir, release, &final_path)?;
            return Ok(final_path);
        }
        let _ = std::fs::remove_file(&final_path);
    }

    let part_path = dir.join(format!("{}-{}.part", release.version, safe_name));
    let mut resp = ureq::get(&release.download_url)
        .header("Accept", "application/octet-stream")
        .header("User-Agent", &format!("OpenAudible/{CURRENT_VERSION}"))
        .call()
        .map_err(|e| format!("Update download failed: {e}"))?;

    let mut file = std::fs::File::create(&part_path)
        .map_err(|e| format!("Could not create staged update file: {e}"))?;
    let mut reader = resp.body_mut().as_reader();
    let mut hasher = release.sha256.as_ref().map(|_| Sha256::new());
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Update download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        if let Some(h) = hasher.as_mut() {
            h.update(&buf[..n]);
        }
        std::io::Write::write_all(&mut file, &buf[..n])
            .map_err(|e| format!("Could not write staged update: {e}"))?;
        total += n as u64;
    }
    drop(file);

    if release.asset_size > 0 && total != release.asset_size {
        let _ = std::fs::remove_file(&part_path);
        return Err(format!(
            "Downloaded size mismatch ({total} != {} bytes)",
            release.asset_size
        ));
    }

    if let (Some(expected), Some(h)) = (release.sha256.as_deref(), hasher) {
        let actual = h.finalize_hex();
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!(
                "Update checksum mismatch (expected {expected}, got {actual})"
            ));
        }
    }

    // Sanity-check APK magic (ZIP PK header) on Android or ELF/Mach-O magic on desktop.
    if !verify_artifact_magic(&part_path, &release.asset_name) {
        let _ = std::fs::remove_file(&part_path);
        return Err("Downloaded update file failed format verification.".into());
    }

    std::fs::rename(&part_path, &final_path)
        .map_err(|e| format!("Could not finalize staged update: {e}"))?;
    // Older staged artifacts go only after the new one is in place, so a failed download keeps
    // the previous staged update usable.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if entry.path() != final_path {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    write_staged_record(&dir, release, &final_path)?;
    Ok(final_path)
}

#[cfg(not(target_arch = "wasm32"))]
fn verify_artifact_magic(path: &std::path::Path, asset_name: &str) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 4];
    if f.read_exact(&mut header).is_err() {
        return false;
    }
    if asset_name.to_ascii_lowercase().ends_with(".apk") {
        // ZIP local file header `PK\x03\x04`
        header == [0x50, 0x4B, 0x03, 0x04]
    } else if cfg!(target_os = "linux") {
        header == [0x7F, b'E', b'L', b'F']
    } else if cfg!(target_os = "macos") {
        matches!(
            header,
            [0xCF, 0xFA, 0xED, 0xFE] | [0xFE, 0xED, 0xFA, 0xCF] | [0xCA, 0xFE, 0xBA, 0xBE]
        )
    } else if cfg!(target_os = "windows") {
        header[0] == b'M' && header[1] == b'Z'
    } else {
        true
    }
}

/// Applies a staged update on desktop or launches the Android package installer.
///
/// Returns `Ok(ApplyOutcome::PermissionNeeded)` on Android when the user must enable
/// "Install unknown apps" first (the OS settings screen has been opened).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    LaunchedInstaller,
    ReplacedBinary,
    PermissionNeeded,
}

#[cfg(target_os = "android")]
pub fn apply_staged_update(staged_path: &str) -> Result<ApplyOutcome, String> {
    match hobel::android::install_apk(std::path::Path::new(staged_path)) {
        Ok(()) => Ok(ApplyOutcome::LaunchedInstaller),
        Err(msg) if msg == "permission_required" => Ok(ApplyOutcome::PermissionNeeded),
        Err(err) => Err(err),
    }
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
pub fn apply_staged_update(staged_path: &str) -> Result<ApplyOutcome, String> {
    let staged = std::path::Path::new(staged_path);
    if !staged.is_file() {
        return Err("Staged update file is missing.".into());
    }
    let current_exe =
        std::env::current_exe().map_err(|e| format!("Could not locate current executable: {e}"))?;
    replace_executable(&current_exe, staged)?;
    Ok(ApplyOutcome::ReplacedBinary)
}

#[cfg(target_arch = "wasm32")]
pub fn apply_staged_update(_staged_path: &str) -> Result<ApplyOutcome, String> {
    Err("Self-updates are not supported in the browser.".into())
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
pub fn replace_executable(
    target_exe: &std::path::Path,
    staged_file: &std::path::Path,
) -> Result<(), String> {
    let parent = target_exe
        .parent()
        .ok_or_else(|| "Current executable has no parent directory.".to_string())?;
    let file_name = target_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("open-audible");
    let tmp_target = parent.join(format!(".{file_name}.update-tmp"));
    std::fs::copy(staged_file, &tmp_target)
        .map_err(|e| format!("Could not copy staged binary beside executable: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&tmp_target, perms)
            .map_err(|e| format!("Could not mark updated binary executable: {e}"))?;
    }
    std::fs::rename(&tmp_target, target_exe)
        .map_err(|e| format!("Could not replace executable atomically: {e}"))?;
    let _ = std::fs::remove_file(staged_file);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_comparison() {
        assert_eq!(parse_semver("v0.1.8"), Some((0, 1, 8)));
        assert_eq!(parse_semver("1.2.3-beta.1"), Some((1, 2, 3)));
        assert!(is_newer_version("0.1.9", "0.1.8"));
        assert!(is_newer_version("v0.2.0", "0.1.9"));
        assert!(is_newer_version("1.0.0", "0.99.99"));
        assert!(!is_newer_version("0.1.8", "0.1.8"));
        assert!(!is_newer_version("0.1.7", "0.1.8"));
    }

    fn listing(assets: &[&str]) -> String {
        let assets: Vec<String> = assets
            .iter()
            .map(|name| {
                format!(
                    r#"{{"name":"{name}","browser_download_url":"https://x/{name}","size":10}}"#
                )
            })
            .collect();
        format!(r#"{{"tag_name":"v0.1.9","assets":[{}]}}"#, assets.join(","))
    }

    fn picked(assets: &[&str], os: &str, arch: &str) -> ReleaseCheck {
        parse_release_json(&listing(assets), "0.1.8", os, arch).unwrap()
    }

    fn asset_of(check: ReleaseCheck) -> String {
        check.into_release().expect("release").asset_name
    }

    #[test]
    fn android_picks_exact_abi_in_any_listing_order() {
        let arm = "oa-arm64-v8a.apk";
        let x86 = "oa-x86_64.apk";
        let uni = "oa-universal.apk";
        for order in [[arm, x86, uni], [uni, x86, arm], [x86, uni, arm]] {
            assert_eq!(asset_of(picked(&order, "android", "aarch64")), arm);
            assert_eq!(asset_of(picked(&order, "android", "x86_64")), x86);
        }
    }

    #[test]
    fn android_falls_back_to_universal_only() {
        let assets = ["oa-universal.apk", "oa-x86_64.apk"];
        assert_eq!(
            asset_of(picked(&assets, "android", "aarch64")),
            "oa-universal.apk"
        );
        assert_eq!(
            asset_of(picked(&["oa-universal.apk"], "android", "x86_64")),
            "oa-universal.apk"
        );
    }

    #[test]
    fn android_never_takes_an_incompatible_apk() {
        // arm64-only listing on an x86_64 device, a generic .apk, a 32-bit ABI and a checksum file.
        let arm_only = ["oa-arm64-v8a.apk", "oa-arm64-v8a.apk.sha256"];
        assert_eq!(
            picked(&arm_only, "android", "x86_64"),
            ReleaseCheck::NoCompatibleBuild {
                version: "0.1.9".into()
            }
        );
        for assets in [
            &["oa.apk"][..],
            &["oa-armeabi-v7a.apk"][..],
            &["oa-universal.apk.sha256"][..],
        ] {
            assert!(matches!(
                picked(assets, "android", "aarch64"),
                ReleaseCheck::NoCompatibleBuild { .. }
            ));
        }
    }

    #[test]
    fn linux_ignores_apk_assets_and_keeps_its_binary() {
        let assets = ["oa-linux-x86_64.apk", "oa-universal.apk"];
        assert!(matches!(
            picked(&assets, "linux", "x86_64"),
            ReleaseCheck::NoCompatibleBuild { .. }
        ));
        let assets = ["oa-linux-x86_64.apk", "oa-linux-x86_64", "oa-arm64-v8a.apk"];
        assert_eq!(
            asset_of(picked(&assets, "linux", "x86_64")),
            "oa-linux-x86_64"
        );
    }

    #[test]
    fn no_compatible_build_differs_from_up_to_date() {
        let json = listing(&["oa-arm64-v8a.apk"]);
        assert_eq!(
            parse_release_json(&json, "0.1.9", "android", "x86_64").unwrap(),
            ReleaseCheck::UpToDate
        );
        assert_eq!(
            parse_release_json(&json, "0.1.8", "android", "x86_64").unwrap(),
            ReleaseCheck::NoCompatibleBuild {
                version: "0.1.9".into()
            }
        );
    }

    #[test]
    fn install_mode_never_installs_on_close_where_unsupported() {
        assert_eq!(InstallMode::resolve(true, false), InstallMode::ExplicitOnly);
        assert_eq!(
            InstallMode::resolve(false, false),
            InstallMode::ExplicitOnly
        );
        assert_eq!(InstallMode::resolve(true, true), InstallMode::OnClose);
        assert_eq!(InstallMode::resolve(false, true), InstallMode::Manual);
    }

    #[test]
    fn parses_github_release_and_picks_platform_asset() {
        let json = r#"{
            "tag_name": "v0.1.9",
            "draft": false,
            "prerelease": false,
            "body": "Bug fixes\nsha256: deadbeef",
            "html_url": "https://github.com/furbyhaxx/openaudible-app/releases/tag/v0.1.9",
            "assets": [
                {
                    "name": "open-audible-linux-x86_64",
                    "browser_download_url": "https://example.invalid/linux",
                    "size": 12345
                },
                {
                    "name": "open-audible-arm64-v8a.apk",
                    "browser_download_url": "https://example.invalid/app.apk",
                    "size": 37000000
                }
            ]
        }"#;

        let android = parse_release_json(json, "0.1.8", "android", "aarch64")
            .unwrap()
            .into_release()
            .expect("android release");
        assert_eq!(android.version, "0.1.9");
        assert_eq!(android.asset_name, "open-audible-arm64-v8a.apk");
        assert_eq!(android.download_url, "https://example.invalid/app.apk");

        let linux = parse_release_json(json, "0.1.8", "linux", "x86_64")
            .unwrap()
            .into_release()
            .expect("linux release");
        assert_eq!(linux.asset_name, "open-audible-linux-x86_64");

        // Same or older version is up to date.
        assert_eq!(
            parse_release_json(json, "0.1.9", "android", "aarch64").unwrap(),
            ReleaseCheck::UpToDate
        );
    }

    #[test]
    fn skips_draft_prerelease_and_extracts_sha256_digest() {
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let draft = r#"{"tag_name":"v0.2.0","draft":true,"assets":[{"name":"app-arm64-v8a.apk","browser_download_url":"https://x","size":1}]}"#;
        assert_eq!(
            parse_release_json(draft, "0.1.8", "android", "aarch64").unwrap(),
            ReleaseCheck::UpToDate
        );

        let pre = r#"{"tag_name":"v0.2.0-rc1","prerelease":true,"assets":[{"name":"app-arm64-v8a.apk","browser_download_url":"https://x","size":1}]}"#;
        assert_eq!(
            parse_release_json(pre, "0.1.8", "android", "aarch64").unwrap(),
            ReleaseCheck::UpToDate
        );

        let with_digest = format!(
            r#"{{
                "tag_name": "v0.1.9",
                "draft": false,
                "prerelease": false,
                "body": "Release notes",
                "assets": [
                    {{"name": "open-audible-arm64-v8a.apk.sha256", "browser_download_url": "https://x/sha", "size": 90}},
                    {{"name": "open-audible-arm64-v8a.apk", "browser_download_url": "https://x/apk", "size": 42, "digest": "sha256:{hash}"}}
                ]
            }}"#
        );
        let rel = parse_release_json(&with_digest, "0.1.8", "android", "aarch64")
            .unwrap()
            .into_release()
            .expect("should pick apk over .sha256");
        assert_eq!(rel.asset_name, "open-audible-arm64-v8a.apk");
        assert_eq!(rel.sha256.as_deref(), Some(hash));

        let body_hash = format!(
            r#"{{
                "tag_name": "v0.1.9",
                "body": "Checksums:\n{hash}  open-audible-arm64-v8a.apk\n",
                "assets": [
                    {{"name": "open-audible-arm64-v8a.apk", "browser_download_url": "https://x/apk", "size": 42}}
                ]
            }}"#
        );
        let rel_body = parse_release_json(&body_hash, "0.1.8", "android", "aarch64")
            .unwrap()
            .into_release()
            .expect("should extract sha256 from body");
        assert_eq!(rel_body.sha256.as_deref(), Some(hash));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn sha256_matches_nist_vectors() {
        let mut empty = Sha256::new();
        empty.update(b"");
        assert_eq!(
            empty.finalize_hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let mut abc = Sha256::new();
        abc.update(b"abc");
        assert_eq!(
            abc.finalize_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let mut multi = Sha256::new();
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        multi.update(&long[..17]);
        multi.update(&long[17..]);
        assert_eq!(
            multi.finalize_hex(),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
    #[test]
    fn replace_executable_swaps_binary_and_cleans_staged_file() {
        let dir = std::env::temp_dir().join(format!("oa-updater-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("open-audible");
        let staged = dir.join("0.1.9-open-audible");
        std::fs::write(&exe, b"old-bin").unwrap();
        std::fs::write(&staged, b"new-bin").unwrap();

        replace_executable(&exe, &staged).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new-bin");
        assert!(!staged.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn staged_release(dir: &std::path::Path, bytes: &[u8]) -> (ReleaseInfo, std::path::PathBuf) {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let path = dir.join("9.9.9-oa-universal.apk");
        std::fs::write(&path, bytes).unwrap();
        let release = ReleaseInfo {
            version: "9.9.9".into(),
            tag: "v9.9.9".into(),
            notes: String::new(),
            html_url: String::new(),
            asset_name: "oa-universal.apk".into(),
            download_url: "http://127.0.0.1:1/oa-universal.apk".into(),
            asset_size: bytes.len() as u64,
            sha256: Some(hasher.finalize_hex()),
        };
        (release, path)
    }

    #[cfg(target_os = "android")]
    const STAGED_TEST_FILE_OK: bool = true;
    #[cfg(not(target_os = "android"))]
    const STAGED_TEST_FILE_OK: bool = false;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn staged_record_survives_restart_only_while_the_file_is_intact() {
        // Uses an ELF-shaped binary on Linux so the record is valid for the host platform.
        let dir = std::env::temp_dir().join(format!("oa-staged-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (mut release, path) = staged_release(&dir, b"\x7fELFpayload");
        let path = {
            let renamed = dir.join("9.9.9-oa-linux-x86_64");
            std::fs::rename(&path, &renamed).unwrap();
            release.asset_name = "oa-linux-x86_64".into();
            renamed
        };
        if !cfg!(target_os = "linux") {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }

        write_staged_record(&dir, &release, &path).unwrap();
        let (loaded, loaded_path) = read_staged_record(&dir, "9.9.8").expect("valid record");
        assert_eq!(loaded, release);
        assert_eq!(loaded_path, path);

        // The app was updated to the staged version or newer: nothing left to offer.
        assert!(read_staged_record(&dir, "9.9.9").is_none());

        // A corrupted file is not offered.
        std::fs::write(&path, b"\x7fELFPAYLOAD").unwrap();
        assert!(read_staged_record(&dir, "9.9.8").is_none());

        // A deleted file is not offered.
        std::fs::remove_file(&path).unwrap();
        assert!(read_staged_record(&dir, "9.9.8").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn staged_record_rejects_path_traversal_and_foreign_platform_assets() {
        let dir = std::env::temp_dir().join(format!("oa-staged-evil-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (release, path) = staged_release(&dir, b"PK\x03\x04payload");
        let record = StagedRecord {
            release: release.clone(),
            file: "../escape.apk".into(),
        };
        std::fs::write(
            dir.join(STAGED_RECORD),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        assert!(read_staged_record(&dir, "9.9.8").is_none());

        // An APK never counts as a desktop update, even when its bytes and checksum are intact.
        write_staged_record(&dir, &release, &path).unwrap();
        assert_eq!(
            read_staged_record(&dir, "9.9.8").is_some(),
            STAGED_TEST_FILE_OK
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
