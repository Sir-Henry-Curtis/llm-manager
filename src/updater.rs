//! Auto-update: check GitHub releases, download and verify the new binary,
//! and apply it on next launch.
//!
//! Update flow:
//! 1. `check_for_update()` queries the GitHub releases API once at startup.
//! 2. If a newer version is found, `GuiState::update_info` is set and the
//!    GUI shows the update banner.
//! 3. The user clicks "Download" → `download_and_stage()` runs on a background
//!    thread, verifies the SHA-256 checksum, and writes the binary to
//!    `{data_dir}/update/llm-manager-staged[.exe]`.
//! 4. The user clicks "Restart to Apply" → `restart_and_apply()` replaces
//!    the current executable and relaunches.

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Duration;

const GITHUB_OWNER: &str = "jlbrian7";
const GITHUB_REPO: &str = "llm-manager";

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    /// Version string of the newer release, e.g. `"0.15.0"`.
    pub version: String,
    /// Direct download URL for the current-platform binary.
    pub asset_url: String,
    /// Direct download URL for the `SHA256SUMS` file (empty if absent).
    pub checksum_url: String,
}

// ---------------------------------------------------------------------------
// Version check
// ---------------------------------------------------------------------------

/// Query the GitHub releases API and return update info if a newer version
/// exists.  Returns `None` when current is up to date or on network failure.
pub fn check_for_update() -> Option<UpdateInfo> {
    check_at(&format!(
        "https://api.github.com/repos/{GITHUB_OWNER}/{GITHUB_REPO}"
    ))
}

pub(crate) fn check_at(api_base: &str) -> Option<UpdateInfo> {
    let url = format!("{api_base}/releases/latest");
    let json: serde_json::Value = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(concat!("llm-manager/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()?
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .ok()?
        .json()
        .ok()?;

    let tag = json.get("tag_name")?.as_str()?;
    let remote = tag.trim_start_matches('v');

    if !is_newer(remote, env!("CARGO_PKG_VERSION")) {
        return None;
    }

    let asset = platform_asset_name();
    let assets = json.get("assets")?.as_array()?;

    let asset_url = assets
        .iter()
        .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(asset))
        .and_then(|a| a.get("browser_download_url")?.as_str())
        .map(str::to_string)?;

    let checksum_url = assets
        .iter()
        .find(|a| a.get("name").and_then(|n| n.as_str()) == Some("SHA256SUMS"))
        .and_then(|a| a.get("browser_download_url")?.as_str())
        .map(str::to_string)
        .unwrap_or_default();

    Some(UpdateInfo {
        version: remote.to_string(),
        asset_url,
        checksum_url,
    })
}

/// Returns `true` when `remote` is semantically newer than `current`.
/// Handles simple `MAJOR.MINOR.PATCH` strings; pre-release suffixes are
/// ignored (compared as 0).
pub(crate) fn is_newer(remote: &str, current: &str) -> bool {
    fn parse(v: &str) -> [u32; 3] {
        let mut parts = v.splitn(3, '.').map(|p| {
            p.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u32>()
                .unwrap_or(0)
        });
        [
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        ]
    }
    parse(remote) > parse(current)
}

// ---------------------------------------------------------------------------
// Platform asset name
// ---------------------------------------------------------------------------

/// Asset filename used in GitHub releases for the current platform.
pub fn platform_asset_name() -> &'static str {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "llm-manager-linux-x86_64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "llm-manager-macos-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "llm-manager-macos-x86_64"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "llm-manager-windows-x86_64.exe"
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
    )))]
    {
        "llm-manager-unknown"
    }
}

// ---------------------------------------------------------------------------
// Download and stage
// ---------------------------------------------------------------------------

fn staged_path() -> PathBuf {
    crate::config::data_dir()
        .join("update")
        .join(crate::config::exe("llm-manager-staged"))
}

/// Returns `true` if a staged binary is waiting to be applied.
pub fn has_staged_update() -> bool {
    staged_path().exists()
}

/// Download the release binary, verify its SHA-256 checksum, and write it
/// to the staging location.  Progress lines are sent to `log`.
pub fn download_and_stage<F>(info: &UpdateInfo, log: &F) -> Result<()>
where
    F: Fn(String),
{
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(300))
        .user_agent(concat!("llm-manager/", env!("CARGO_PKG_VERSION")))
        .build()?;

    let stage_dir = staged_path()
        .parent()
        .expect("staged path has parent")
        .to_path_buf();
    std::fs::create_dir_all(&stage_dir).context("Creating update staging dir")?;

    log(format!("Downloading v{}…", info.version));
    let bytes = client
        .get(&info.asset_url)
        .send()
        .context("GET binary")?
        .error_for_status()
        .context("binary download HTTP error")?
        .bytes()
        .context("Reading binary body")?;

    log(format!("Downloaded {:.1} MB", bytes.len() as f64 / 1_048_576.0));

    if !info.checksum_url.is_empty() {
        log("Verifying SHA-256 checksum…".to_string());
        let checksums = client
            .get(&info.checksum_url)
            .send()
            .context("GET SHA256SUMS")?
            .text()
            .context("Reading SHA256SUMS")?;

        let asset = platform_asset_name();
        let expected = checksums
            .lines()
            .find(|l| l.contains(asset))
            .and_then(|l| l.split_whitespace().next())
            .ok_or_else(|| {
                anyhow::anyhow!("Checksum for '{asset}' not found in SHA256SUMS")
            })?;

        let actual = sha256_hex(&bytes);
        anyhow::ensure!(
            actual == expected,
            "SHA-256 mismatch: expected {expected}, got {actual}"
        );
        log("✓ Checksum verified".to_string());
    } else {
        log("⚠ No SHA256SUMS file in release — skipping verification".to_string());
    }

    let staged = staged_path();
    std::fs::write(&staged, &bytes).context("Writing staged binary")?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&staged)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&staged, perms)?;
    }

    log("✓ Update staged — click 'Restart to Apply'".to_string());
    Ok(())
}

fn sha256_hex(data: &[u8]) -> String {
    let hash = Sha256::digest(data);
    let mut s = String::with_capacity(64);
    for byte in hash.iter() {
        write!(s, "{byte:02x}").expect("write to String");
    }
    s
}

// ---------------------------------------------------------------------------
// Apply
// ---------------------------------------------------------------------------

/// Replace the running binary with the staged update and relaunch.
///
/// - **Unix**: `rename(staged, exe)` (atomic) then `exec` the new binary.
/// - **Windows**: launch a detached PowerShell snippet that waits ~1.5 s,
///   copies the staged binary over the current exe, then relaunches; the
///   current process exits immediately.
pub fn restart_and_apply() -> Result<()> {
    let staged = staged_path();
    anyhow::ensure!(staged.exists(), "No staged update found at {}", staged.display());

    let exe = std::env::current_exe().context("Resolving current exe")?;

    #[cfg(unix)]
    {
        std::fs::rename(&staged, &exe).context("Replacing binary")?;
        use std::os::unix::process::CommandExt;
        let err = std::process::Command::new(&exe)
            .args(std::env::args().skip(1))
            .exec();
        anyhow::bail!("exec failed: {err}");
    }

    #[cfg(windows)]
    {
        let staged_s = staged.to_string_lossy();
        let exe_s = exe.to_string_lossy();
        let script = format!(
            "Start-Sleep -Milliseconds 1500; \
             Copy-Item -Path '{staged_s}' -Destination '{exe_s}' -Force; \
             Remove-Item -Path '{staged_s}' -Force; \
             Start-Process -FilePath '{exe_s}'"
        );
        std::process::Command::new("powershell")
            .args(["-WindowStyle", "Hidden", "-NonInteractive", "-Command", &script])
            .spawn()
            .context("Launching PowerShell updater")?;
        std::process::exit(0);
    }

    #[cfg(not(any(unix, windows)))]
    anyhow::bail!("Self-update not supported on this platform");
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_newer_detects_minor_bump() {
        assert!(is_newer("0.15.0", "0.14.0"));
        assert!(is_newer("1.0.0", "0.14.0"));
        assert!(is_newer("0.14.1", "0.14.0"));
    }

    #[test]
    fn is_newer_same_version_is_false() {
        assert!(!is_newer("0.14.0", "0.14.0"));
        assert!(!is_newer("0.13.0", "0.14.0"));
    }

    #[test]
    fn is_newer_strips_prerelease_suffix() {
        // "0.15.0-rc.1" → parsed as 0.15.0 (pre-release ignored)
        assert!(is_newer("0.15.0-rc.1", "0.14.0"));
    }

    #[test]
    fn check_at_returns_none_when_current_is_latest() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("GET", "/releases/latest")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"tag_name":"v0.1.0","assets":[]}"#)
            .create();
        // Current version (from Cargo.toml) is higher than v0.1.0
        assert!(check_at(&server.url()).is_none());
    }

    #[test]
    fn check_at_finds_newer_version() {
        let mut server = mockito::Server::new();
        let asset = platform_asset_name();
        let body = format!(
            r#"{{
                "tag_name": "v99.0.0",
                "assets": [
                    {{"name": "{asset}", "browser_download_url": "https://example.com/bin"}},
                    {{"name": "SHA256SUMS", "browser_download_url": "https://example.com/sums"}}
                ]
            }}"#
        );
        let _m = server
            .mock("GET", "/releases/latest")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(body)
            .create();

        let info = check_at(&server.url()).expect("should find v99.0.0");
        assert_eq!(info.version, "99.0.0");
        assert_eq!(info.asset_url, "https://example.com/bin");
        assert_eq!(info.checksum_url, "https://example.com/sums");
    }

    #[test]
    fn sha256_hex_is_correct_length() {
        let h = sha256_hex(b"hello world");
        assert_eq!(h.len(), 64);
        assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
