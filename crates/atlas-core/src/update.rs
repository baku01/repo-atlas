//! Self-update from GitHub Releases.
//!
//! Flow: [`check`] asks the GitHub API for the latest release → [`download`] fetches the
//! platform archive plus `SHA256SUMS.txt` (and its Ed25519 signature when a public key was
//! compiled in) and verifies both → [`install`] swaps the application in place →
//! [`relaunch`] starts the new version. Nothing here touches the network unless called.
//!
//! Asset naming (produced by the release workflow):
//! `repo-atlas-v<version>-<macos|windows>-<aarch64|x86_64>.zip`, `SHA256SUMS.txt`,
//! `SHA256SUMS.txt.sig` (base64 Ed25519 signature of `SHA256SUMS.txt`).

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

const MAX_ASSET_BYTES: u64 = 400 * 1024 * 1024;
const SUMS_NAME: &str = "SHA256SUMS.txt";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Windows,
    Linux,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Os::MacOs => "macos",
            Os::Windows => "windows",
            Os::Linux => "linux",
        }
    }
}

pub fn current_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86_64"
    }
}

/// Everything needed to talk to the update channel. Built from compile-time settings.
#[derive(Debug, Clone)]
pub struct UpdateConfig {
    /// `owner/name` of the GitHub repository publishing releases.
    pub repo: String,
    pub current: Version,
    /// Ed25519 public key; when set, a valid signature over `SHA256SUMS.txt` is mandatory.
    pub pubkey: Option<[u8; 32]>,
    pub os: Os,
    pub arch: &'static str,
}

impl UpdateConfig {
    /// `None` when the binary was built without `ATLAS_UPDATE_REPO` (local/dev builds).
    pub fn from_build() -> Option<UpdateConfig> {
        let repo = option_env!("ATLAS_UPDATE_REPO")?.trim().to_string();
        if repo.is_empty() || !repo.contains('/') {
            return None;
        }
        let current = Version::parse(env!("CARGO_PKG_VERSION")).ok()?;
        // An empty key means "unsigned release"; a non-empty but malformed key must not
        // silently turn signature checking off, so it disables updates instead.
        let pubkey = match option_env!("ATLAS_UPDATE_PUBKEY").map(str::trim) {
            Some(text) if !text.is_empty() => Some(decode_pubkey(text)?),
            _ => None,
        };
        Some(UpdateConfig {
            repo,
            current,
            pubkey,
            os: Os::current(),
            arch: current_arch(),
        })
    }

    pub fn asset_name(&self, version: &Version) -> String {
        asset_name(version, self.os, self.arch)
    }
}

fn decode_pubkey(text: &str) -> Option<[u8; 32]> {
    let bytes = decode_base64(text)?;
    <[u8; 32]>::try_from(bytes.as_slice()).ok()
}

pub fn asset_name(version: &Version, os: Os, arch: &str) -> String {
    format!("repo-atlas-v{version}-{}-{arch}.zip", os.slug())
}

#[derive(Debug, Clone)]
pub struct AssetInfo {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub version: Version,
    pub tag: String,
    pub notes: String,
    pub html_url: String,
    pub assets: Vec<AssetInfo>,
}

impl ReleaseInfo {
    pub fn asset(&self, name: &str) -> Option<&AssetInfo> {
        self.assets.iter().find(|a| a.name == name)
    }
}

pub fn is_newer(current: &Version, candidate: &Version) -> bool {
    candidate > current
}

/// Parses the JSON of `GET /repos/{repo}/releases/latest`. Drafts and pre-releases yield `None`.
pub fn parse_release(value: &Value) -> Option<ReleaseInfo> {
    if value["draft"].as_bool().unwrap_or(false) || value["prerelease"].as_bool().unwrap_or(false) {
        return None;
    }
    let tag = value["tag_name"].as_str()?.to_string();
    let version = Version::parse(tag.trim_start_matches(['v', 'V'])).ok()?;
    let assets = value["assets"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|item| {
                    Some(AssetInfo {
                        name: item["name"].as_str()?.to_string(),
                        url: item["browser_download_url"].as_str()?.to_string(),
                        size: item["size"].as_u64().unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(ReleaseInfo {
        version,
        tag,
        notes: value["body"].as_str().unwrap_or("").to_string(),
        html_url: value["html_url"].as_str().unwrap_or("").to_string(),
        assets,
    })
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(concat!("repo-atlas-updater/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .redirects(8)
        .build()
}

fn map_ureq(error: ureq::Error) -> Error {
    match error {
        ureq::Error::Status(404, _) => Error::NotFound("release not found".to_string()),
        ureq::Error::Status(code, _) => Error::Server {
            status: code,
            message: "update server error".to_string(),
        },
        ureq::Error::Transport(transport) => Error::Network(transport.to_string()),
    }
}

/// Asks GitHub for the latest published release; returns it only when newer than the
/// running version and carrying an archive for this platform.
pub fn check(config: &UpdateConfig) -> Result<Option<ReleaseInfo>> {
    let url = format!(
        "https://api.github.com/repos/{}/releases/latest",
        config.repo
    );
    let response = agent()
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .set("X-GitHub-Api-Version", "2022-11-28")
        .call();
    let response = match response {
        Ok(r) => r,
        // A repository without releases is not an error for the user.
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(other) => return Err(map_ureq(other)),
    };
    let mut body = String::new();
    response
        .into_reader()
        .take(8 * 1024 * 1024)
        .read_to_string(&mut body)
        .map_err(|e| Error::Network(e.to_string()))?;
    let value: Value = serde_json::from_str(&body)?;
    let Some(release) = parse_release(&value) else {
        return Ok(None);
    };
    if !is_newer(&config.current, &release.version) {
        return Ok(None);
    }
    if release
        .asset(&config.asset_name(&release.version))
        .is_none()
    {
        return Ok(None);
    }
    Ok(Some(release))
}

fn download_bytes(url: &str, limit: u64) -> Result<Vec<u8>> {
    let response = agent()
        .get(url)
        .set("Accept", "application/octet-stream")
        .call()
        .map_err(map_ureq)?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(limit)
        .read_to_end(&mut bytes)
        .map_err(|e| Error::Network(e.to_string()))?;
    Ok(bytes)
}

fn download_file(url: &str, destination: &Path, limit: u64) -> Result<String> {
    let response = agent()
        .get(url)
        .set("Accept", "application/octet-stream")
        .call()
        .map_err(map_ureq)?;
    let partial = destination.with_extension("part");
    let mut reader = response.into_reader().take(limit);
    let mut file = File::create(&partial)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|e| Error::Network(e.to_string()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])?;
    }
    file.flush()?;
    drop(file);
    fs::rename(&partial, destination)?;
    Ok(to_hex(&hasher.finalize()))
}

fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

/// Finds the SHA-256 for `file_name` in `sha256sum` formatted text.
pub fn find_checksum(sums: &str, file_name: &str) -> Option<String> {
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        if name.trim_start_matches('*') == file_name && hash.len() == 64 {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Verifies a base64 Ed25519 signature over `message`.
pub fn verify_signature(message: &[u8], signature_b64: &str, pubkey: &[u8; 32]) -> Result<()> {
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    let raw = decode_base64(signature_b64.trim())
        .ok_or_else(|| Error::Invalid("signature is not valid base64".to_string()))?;
    let signature = Signature::from_slice(&raw)
        .map_err(|_| Error::Invalid("signature has the wrong length".to_string()))?;
    let key = VerifyingKey::from_bytes(pubkey)
        .map_err(|_| Error::Invalid("embedded update key is invalid".to_string()))?;
    key.verify(message, &signature)
        .map_err(|_| Error::Invalid("update signature verification failed".to_string()))
}

/// Downloads and verifies the archive for this platform into `dir`; returns its path.
pub fn download(config: &UpdateConfig, release: &ReleaseInfo, dir: &Path) -> Result<PathBuf> {
    let name = config.asset_name(&release.version);
    let archive = release
        .asset(&name)
        .ok_or_else(|| Error::NotFound(format!("release asset {name}")))?;
    let sums_asset = release
        .asset(SUMS_NAME)
        .ok_or_else(|| Error::NotFound(format!("release asset {SUMS_NAME}")))?;
    fs::create_dir_all(dir)?;

    let sums_bytes = download_bytes(&sums_asset.url, 1024 * 1024)?;
    if let Some(pubkey) = &config.pubkey {
        let sig_asset = release
            .asset(&format!("{SUMS_NAME}.sig"))
            .ok_or_else(|| Error::Invalid("release is not signed".to_string()))?;
        let signature = download_bytes(&sig_asset.url, 4096)?;
        let signature = String::from_utf8_lossy(&signature).into_owned();
        verify_signature(&sums_bytes, &signature, pubkey)?;
    }
    let sums = String::from_utf8_lossy(&sums_bytes).into_owned();
    let expected = find_checksum(&sums, &name)
        .ok_or_else(|| Error::Invalid(format!("no checksum listed for {name}")))?;

    let destination = dir.join(&name);
    let actual = download_file(&archive.url, &destination, MAX_ASSET_BYTES)?;
    if actual != expected {
        let _ = fs::remove_file(&destination);
        return Err(Error::Invalid(format!(
            "checksum mismatch for {name}: expected {expected}, got {actual}"
        )));
    }
    Ok(destination)
}

/// How to start the freshly installed version.
#[derive(Debug, Clone)]
pub enum Relaunch {
    /// macOS: the `.app` bundle to open.
    App(PathBuf),
    /// Windows / other: the executable to spawn.
    Exe(PathBuf),
}

fn extract_zip(zip_path: &Path, destination: &Path) -> Result<()> {
    if destination.exists() {
        fs::remove_dir_all(destination)?;
    }
    fs::create_dir_all(destination)?;
    let file = File::open(zip_path)?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| Error::Invalid(format!("bad archive: {e}")))?;
    archive
        .extract(destination)
        .map_err(|e| Error::Io(format!("cannot extract update: {e}")))
}

/// Replaces the running application with the contents of `zip_path`.
///
/// * macOS: swaps the whole `.app` bundle (replacing only the executable would break the
///   code-signature seal).
/// * Windows: renames the running `.exe` to `.old`, moves the new one in place.
pub fn install(zip_path: &Path) -> Result<Relaunch> {
    let exe = std::env::current_exe()?;
    match Os::current() {
        Os::MacOs => install_macos(zip_path, &exe),
        Os::Windows => install_windows(zip_path, &exe),
        Os::Linux => Err(Error::Unsupported(
            "in-place updates are not available on this platform".to_string(),
        )),
    }
}

fn install_macos(zip_path: &Path, exe: &Path) -> Result<Relaunch> {
    let app = exe
        .ancestors()
        .nth(3)
        .filter(|p| p.extension().map(|e| e == "app").unwrap_or(false))
        .ok_or_else(|| Error::Unsupported("not running from an .app bundle".to_string()))?
        .to_path_buf();
    let parent = app
        .parent()
        .ok_or_else(|| Error::Io("application has no parent folder".to_string()))?;
    let staging = parent.join(".repo-atlas-update");
    extract_zip(zip_path, &staging)?;
    let new_app = fs::read_dir(&staging)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .find(|path| path.extension().map(|e| e == "app").unwrap_or(false))
        .ok_or_else(|| Error::Invalid("archive contains no .app bundle".to_string()))?;
    let backup = parent.join(".repo-atlas-previous.app");
    if backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }
    fs::rename(&app, &backup).map_err(|e| {
        Error::Io(format!(
            "cannot replace {} ({e}); download the update manually",
            app.display()
        ))
    })?;
    if let Err(error) = fs::rename(new_app, &app) {
        let _ = fs::rename(&backup, &app);
        return Err(Error::Io(format!("cannot install update: {error}")));
    }
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_dir_all(&backup);
    Ok(Relaunch::App(app))
}

fn install_windows(zip_path: &Path, exe: &Path) -> Result<Relaunch> {
    let dir = exe
        .parent()
        .ok_or_else(|| Error::Io("executable has no parent folder".to_string()))?;
    let staging = dir.join("update-staging");
    extract_zip(zip_path, &staging)?;
    let exe_name = exe
        .file_name()
        .ok_or_else(|| Error::Io("executable has no name".to_string()))?;
    let mut new_exe = staging.join(exe_name);
    if !new_exe.exists() {
        new_exe = fs::read_dir(&staging)?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .find(|path| path.extension().map(|e| e == "exe").unwrap_or(false))
            .ok_or_else(|| Error::Invalid("archive contains no executable".to_string()))?;
    }
    let old = old_exe_path(exe);
    if old.exists() {
        let _ = fs::remove_file(&old);
    }
    fs::rename(exe, &old).map_err(|e| {
        Error::Io(format!(
            "cannot replace {} ({e}); download the update manually",
            exe.display()
        ))
    })?;
    if let Err(error) = fs::rename(&new_exe, exe).or_else(|_| fs::copy(&new_exe, exe).map(|_| ())) {
        let _ = fs::rename(&old, exe);
        return Err(Error::Io(format!("cannot install update: {error}")));
    }
    let _ = fs::remove_dir_all(&staging);
    Ok(Relaunch::Exe(exe.to_path_buf()))
}

fn old_exe_path(exe: &Path) -> PathBuf {
    let mut name = exe.as_os_str().to_os_string();
    name.push(".old");
    PathBuf::from(name)
}

/// Starts the new version. The caller should quit the current process afterwards.
pub fn relaunch(target: &Relaunch) -> Result<()> {
    let mut command = match target {
        Relaunch::App(app) => {
            let mut c = std::process::Command::new("open");
            c.arg("-n").arg(app);
            c
        }
        Relaunch::Exe(exe) => std::process::Command::new(exe),
    };
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| Error::Io(format!("cannot restart: {e}")))
}

/// Removes leftovers from a previous in-place update (Windows `.old` binary, staging dirs).
pub fn cleanup_stale() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = fs::remove_file(old_exe_path(&exe));
        if let Some(dir) = exe.parent() {
            let _ = fs::remove_dir_all(dir.join("update-staging"));
        }
    }
}

/// Minimal standard-alphabet base64 decoder (padding optional, whitespace ignored).
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes() {
        assert_eq!(decode_base64("aGVsbG8="), Some(b"hello".to_vec()));
        assert_eq!(decode_base64("aGVsbG8"), Some(b"hello".to_vec()));
        assert_eq!(decode_base64("aGVs\nbG8="), Some(b"hello".to_vec()));
        assert_eq!(decode_base64("a$b"), None);
    }

    #[test]
    fn asset_names() {
        let v = Version::parse("1.2.3").unwrap();
        assert_eq!(
            asset_name(&v, Os::MacOs, "aarch64"),
            "repo-atlas-v1.2.3-macos-aarch64.zip"
        );
        assert_eq!(
            asset_name(&v, Os::Windows, "x86_64"),
            "repo-atlas-v1.2.3-windows-x86_64.zip"
        );
    }

    #[test]
    fn version_comparison() {
        let a = Version::parse("0.9.0").unwrap();
        let b = Version::parse("0.10.0").unwrap();
        assert!(is_newer(&a, &b));
        assert!(!is_newer(&b, &a));
        assert!(!is_newer(&b, &b));
        let pre = Version::parse("1.0.0-rc.1").unwrap();
        let rel = Version::parse("1.0.0").unwrap();
        assert!(is_newer(&pre, &rel));
    }

    #[test]
    fn release_parsing() {
        let value = serde_json::json!({
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/o/r/releases/tag/v0.2.0",
            "body": "notes",
            "draft": false,
            "prerelease": false,
            "assets": [
                {"name": "repo-atlas-v0.2.0-macos-aarch64.zip", "browser_download_url": "https://x/a.zip", "size": 10},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://x/s.txt", "size": 1}
            ]
        });
        let release = parse_release(&value).unwrap();
        assert_eq!(release.version, Version::parse("0.2.0").unwrap());
        assert!(release.asset("SHA256SUMS.txt").is_some());
        let draft = serde_json::json!({"tag_name": "v1.0.0", "draft": true});
        assert!(parse_release(&draft).is_none());
        let bad_tag = serde_json::json!({"tag_name": "nightly"});
        assert!(parse_release(&bad_tag).is_none());
    }

    #[test]
    fn checksum_lookup() {
        let hash = "a".repeat(64);
        let sums =
            format!("{hash}  repo-atlas-v1.0.0-macos-aarch64.zip\n{hash} *other.zip\nbad line\n");
        assert_eq!(
            find_checksum(&sums, "repo-atlas-v1.0.0-macos-aarch64.zip"),
            Some(hash.clone())
        );
        assert_eq!(find_checksum(&sums, "other.zip"), Some(hash));
        assert_eq!(find_checksum(&sums, "missing.zip"), None);
    }

    #[test]
    fn signature_rejects_garbage() {
        let key = [7u8; 32];
        assert!(verify_signature(b"msg", "not base64!", &key).is_err());
        assert!(verify_signature(b"msg", "aGVsbG8=", &key).is_err());
    }

    #[test]
    fn hex_encoding() {
        assert_eq!(to_hex(&[0, 15, 255]), "000fff");
    }

    #[test]
    fn old_path_appends_suffix() {
        assert_eq!(
            old_exe_path(Path::new("/x/repo-atlas.exe")),
            PathBuf::from("/x/repo-atlas.exe.old")
        );
    }
}
