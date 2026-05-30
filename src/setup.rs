use anyhow::{bail, Context, Result};
use colored::Colorize;
use flate2::read::GzDecoder;
use indicatif::{ProgressBar, ProgressStyle};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tar::Archive;

use crate::app_log;
use crate::config::{config_path, data_dir, exe, venv_bin_dir, venv_dir, AppConfig};
use crate::process;

#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
}
#[cfg(not(windows))]
fn no_window(_cmd: &mut Command) {}

// ---------------------------------------------------------------------------
// Component status
// ---------------------------------------------------------------------------

/// Health and version information for one managed component.
#[derive(Debug, Clone)]
pub struct ComponentInfo {
    pub is_ok: bool,
    /// Version string reported by the component, or empty if not installed.
    pub version: String,
}

/// Aggregate status of all components llm-manager depends on.
#[derive(Debug, Clone)]
pub struct ComponentStatus {
    pub uv: ComponentInfo,
    pub venv_python: ComponentInfo,
    pub litellm: ComponentInfo,
    pub ollama: ComponentInfo,
    /// llama-server (llama.cpp HTTP server) — optional, only needed for split GGUFs.
    pub llama_server: ComponentInfo,
}

impl ComponentStatus {
    /// True when the three required components (uv, venv, LiteLLM) are all
    /// present.  Ollama is checked separately; its absence is a warning, not
    /// a hard failure.
    #[allow(dead_code)]
    pub fn all_required_ok(&self) -> bool {
        self.uv.is_ok && self.venv_python.is_ok && self.litellm.is_ok
    }

    /// Names of required components that are missing (Ollama and llama-server
    /// are optional so they are not included).
    pub fn missing(&self) -> Vec<&str> {
        let mut v = Vec::new();
        if !self.uv.is_ok {
            v.push("uv");
        }
        if !self.venv_python.is_ok {
            v.push("Python venv");
        }
        if !self.litellm.is_ok {
            v.push("LiteLLM");
        }
        if !self.ollama.is_ok {
            v.push("Ollama");
        }
        v
    }
}

/// Check each component independently and return the aggregate status.
/// This is safe to call from a background thread.
pub fn component_status() -> ComponentStatus {
    ComponentStatus {
        uv: check_uv_component(),
        venv_python: check_venv_python_component(),
        litellm: check_litellm_component(),
        ollama: check_ollama_component(),
        llama_server: check_llama_server_component(),
    }
}

fn version_of(cmd: &Path, arg: &str) -> String {
    let mut command = Command::new(cmd);
    command
        .arg(arg)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut command);
    command
        .output()
        .ok()
        .map(|o| {
            let out = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if out.is_empty() {
                String::from_utf8_lossy(&o.stderr).trim().to_string()
            } else {
                out
            }
        })
        .unwrap_or_default()
}

fn check_uv_component() -> ComponentInfo {
    let path = data_dir().join(exe("uv"));
    if path.exists() {
        ComponentInfo {
            is_ok: true,
            version: version_of(&path, "--version"),
        }
    } else {
        ComponentInfo {
            is_ok: false,
            version: String::new(),
        }
    }
}

fn check_venv_python_component() -> ComponentInfo {
    let path = venv_bin_dir().join(exe("python"));
    if path.exists() {
        ComponentInfo {
            is_ok: true,
            version: version_of(&path, "--version"),
        }
    } else {
        ComponentInfo {
            is_ok: false,
            version: String::new(),
        }
    }
}

fn check_litellm_component() -> ComponentInfo {
    let path = venv_bin_dir().join(exe("litellm"));
    if path.exists() {
        ComponentInfo {
            is_ok: true,
            version: version_of(&path, "--version"),
        }
    } else {
        ComponentInfo {
            is_ok: false,
            version: String::new(),
        }
    }
}

fn check_ollama_component() -> ComponentInfo {
    let is_ok = ollama_installed();
    let version = if is_ok {
        let cmd = ollama_cmd();
        let mut command = Command::new(cmd);
        command
            .arg("--version")
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        no_window(&mut command);
        command
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .unwrap_or_default()
            .trim()
            .to_string()
    } else {
        String::new()
    };
    ComponentInfo { is_ok, version }
}

fn check_llama_server_component() -> ComponentInfo {
    // Check the bundled path first, then fall back to PATH.
    let bundled = data_dir().join("bin").join(exe("llama-server"));
    let cmd: std::path::PathBuf = if bundled.exists() {
        bundled
    } else {
        std::path::PathBuf::from(exe("llama-server"))
    };
    let version = version_of(&cmd, "--version");
    let is_ok = !version.is_empty();
    ComponentInfo { is_ok, version }
}

// ---------------------------------------------------------------------------
// Subprocess helper — piped I/O + stdin slot
// ---------------------------------------------------------------------------

/// Spawn `cmd` with piped stdout, stderr, and stdin.  Lines from stdout and
/// stderr are forwarded to `log` in background threads.  The stdin write-end
/// is placed into `stdin_slot` so the GUI input bar can send text to the
/// process; it is cleared when the process exits.  Blocks until the process
/// finishes and all I/O threads have joined.
pub fn spawn_logged_cmd<F>(
    cmd: &mut Command,
    stdin_slot: &Arc<Mutex<Option<SyncSender<String>>>>,
    log: &F,
) -> Result<std::process::ExitStatus>
where
    F: Fn(String) + Send + Clone + 'static,
{
    use std::io::{BufRead, BufReader, Write};

    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::piped());
    no_window(cmd);

    let mut child = cmd.spawn().context("Spawning subprocess")?;

    // Install stdin channel.
    let (tx, rx) = std::sync::mpsc::sync_channel::<String>(32);
    *stdin_slot.lock().unwrap() = Some(tx);

    let child_stdin = child.stdin.take();
    let stdin_thread = std::thread::spawn(move || {
        if let Some(mut stdin) = child_stdin {
            while let Ok(line) = rx.recv() {
                let _ = writeln!(stdin, "{line}");
            }
        }
    });

    // stdout thread
    let log_out = log.clone();
    let t_out = child.stdout.take().map(|stdout| {
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                log_out(line);
            }
        })
    });

    // stderr thread (merged into same log channel)
    let log_err = log.clone();
    let t_err = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                log_err(line);
            }
        })
    });

    let status = child.wait().context("Waiting for subprocess")?;

    // Drop sender → stdin thread finishes.
    *stdin_slot.lock().unwrap() = None;
    let _ = stdin_thread.join();
    if let Some(t) = t_out {
        let _ = t.join();
    }
    if let Some(t) = t_err {
        let _ = t.join();
    }

    Ok(status)
}

// ---------------------------------------------------------------------------
// Targeted repair — only re-installs missing components
// ---------------------------------------------------------------------------

/// Re-run only the setup steps whose components are currently missing.
/// Output is forwarded line-by-line through `log`.  The subprocess stdin slot
/// is wired so the user can respond to interactive prompts via the GUI.
pub fn repair_missing<F>(stdin_slot: &Arc<Mutex<Option<SyncSender<String>>>>, log: F) -> Result<()>
where
    F: Fn(String) + Send + Clone + 'static,
{
    fs::create_dir_all(data_dir())?;

    let status = component_status();
    let uv_path = data_dir().join(exe("uv"));

    // --- uv ---
    if !status.uv.is_ok {
        log("Installing uv…".to_string());
        ensure_uv().map_err(|e| {
            log(format!("✗ uv install failed: {e}"));
            e
        })?;
        log("✓ uv ready".to_string());
    }

    // --- Python venv ---
    if !status.venv_python.is_ok && uv_path.exists() {
        let venv = venv_dir();
        if venv.exists() {
            log("Removing broken virtual environment…".to_string());
            fs::remove_dir_all(&venv).context("Removing broken venv")?;
        }
        log("Creating Python virtual environment…".to_string());
        let mut cmd = Command::new(&uv_path);
        cmd.args(["venv", venv.to_str().unwrap()]);
        let s = spawn_logged_cmd(&mut cmd, stdin_slot, &log).context("Running `uv venv`")?;
        if !s.success() {
            bail!("`uv venv` exited {:?}", s.code());
        }
        log("✓ Python virtual environment created".to_string());
    }

    // --- LiteLLM ---
    if !status.litellm.is_ok && uv_path.exists() {
        let python = venv_bin_dir().join(exe("python"));
        log("Installing LiteLLM + Prisma…".to_string());
        let mut cmd = Command::new(&uv_path);
        cmd.args([
            "pip",
            "install",
            "--python",
            python.to_str().unwrap(),
            "litellm[proxy]",
            "prisma",
        ]);
        let s = spawn_logged_cmd(&mut cmd, stdin_slot, &log).context("Running `uv pip install`")?;
        if !s.success() {
            bail!("`uv pip install litellm[proxy]` exited {:?}", s.code());
        }
        log("✓ LiteLLM installed".to_string());

        // Prisma client generation
        let schema = prisma_schema_path();
        if schema.exists() {
            log("Generating Prisma client…".to_string());
            let schema_dir = schema.parent().unwrap();
            let prisma_bin = venv_bin_dir().join(exe("prisma"));
            let path_env = prepend_venv_to_path();
            let mut cmd = Command::new(&prisma_bin);
            cmd.arg("generate")
                .arg("--schema")
                .arg(&schema)
                .current_dir(schema_dir)
                .env("PATH", &path_env);
            let s = spawn_logged_cmd(&mut cmd, stdin_slot, &log)
                .context("Running `prisma generate`")?;
            if s.success() {
                log("✓ Prisma client generated".to_string());
            } else {
                log("! prisma generate failed — DB admin UI won't work, API is fine".to_string());
            }
        }
    }

    // --- Ollama ---
    if !status.ollama.is_ok {
        log("Installing Ollama…".to_string());
        match install_ollama_logged(stdin_slot, &log) {
            Ok(()) => log("✓ Ollama installed".to_string()),
            Err(e) => log(format!(
                "! Ollama install failed: {e} — install manually from https://ollama.com"
            )),
        }
    }

    prepare_database_after_setup(log)?;

    Ok(())
}

// uv version bundled by this binary
const UV_VERSION: &str = "0.7.6";

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

pub fn is_ready() -> bool {
    let python = venv_bin_dir().join(exe("python"));
    let litellm = venv_bin_dir().join(exe("litellm"));
    python.exists() && litellm.exists()
}

/// Full setup: download uv, create venv, install litellm, install ollama.
pub fn run_setup(force: bool) -> Result<()> {
    if is_ready() && !force {
        app_log::push(format!(
            "{} LiteLLM environment already set up at {}",
            "✓".green().bold(),
            venv_dir().display()
        ));
        prepare_database_after_setup(app_log::push)?;
        app_log::push(format!(
            "  Run {} to reinstall.",
            "`llm-manager setup --force`".cyan()
        ));
        return Ok(());
    }

    app_log::push(format!(
        "{} Setting up LiteLLM environment...",
        "→".blue().bold()
    ));

    fs::create_dir_all(data_dir())?;

    let uv_path = ensure_uv()?;
    create_venv(&uv_path)?;
    install_litellm(&uv_path)?;
    ensure_ollama_cli();
    prepare_database_after_setup(app_log::push)?;

    app_log::push(format!(
        "{} Setup complete. Run {} to start LiteLLM.",
        "✓".green().bold(),
        "`llm-manager start`".cyan()
    ));
    Ok(())
}

fn prepare_database_after_setup<F>(log: F) -> Result<()>
where
    F: Fn(String),
{
    log("Checking PostgreSQL and LiteLLM database schema…".to_string());
    let cfg_path = config_path();
    let mut cfg = AppConfig::load(&cfg_path).unwrap_or_else(|_| AppConfig::default_with_models());
    match process::ensure_database_ready(&mut cfg) {
        Ok(_) => {
            log("✓ LiteLLM database is ready.".to_string());
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// Return path to the uv binary, downloading it if needed.
pub fn ensure_uv() -> Result<PathBuf> {
    let uv_path = uv_bin_path();
    if uv_path.exists() {
        return Ok(uv_path);
    }
    download_uv(&uv_path)?;
    Ok(uv_path)
}

// ---------------------------------------------------------------------------
// Internals — paths
// ---------------------------------------------------------------------------

fn uv_bin_path() -> PathBuf {
    data_dir().join(exe("uv"))
}

fn venv_python() -> PathBuf {
    venv_bin_dir().join(exe("python"))
}

pub fn prisma_schema_path() -> PathBuf {
    // Python 3.12 is what uv creates by default; if the minor version ever
    // changes, this path would need updating.
    let py_lib = if cfg!(windows) {
        venv_dir().join("Lib").join("site-packages")
    } else {
        venv_dir()
            .join("lib")
            .join("python3.12")
            .join("site-packages")
    };
    py_lib.join("litellm").join("proxy").join("schema.prisma")
}

pub fn prepend_venv_to_path() -> String {
    format!(
        "{}{}{}",
        venv_bin_dir().display(),
        if cfg!(windows) { ";" } else { ":" },
        std::env::var("PATH").unwrap_or_default()
    )
}

// ---------------------------------------------------------------------------
// Internals — uv download
// ---------------------------------------------------------------------------

fn uv_download_url() -> String {
    let (target, ext) = if cfg!(target_os = "windows") {
        if cfg!(target_arch = "x86_64") {
            ("x86_64-pc-windows-msvc", "zip")
        } else {
            panic!("Unsupported architecture for uv download on Windows");
        }
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            ("aarch64-apple-darwin", "tar.gz")
        } else {
            ("x86_64-apple-darwin", "tar.gz")
        }
    } else {
        // Linux
        if cfg!(target_arch = "x86_64") {
            ("x86_64-unknown-linux-musl", "tar.gz")
        } else if cfg!(target_arch = "aarch64") {
            ("aarch64-unknown-linux-musl", "tar.gz")
        } else {
            panic!("Unsupported architecture for uv download");
        }
    };
    format!("https://github.com/astral-sh/uv/releases/download/{UV_VERSION}/uv-{target}.{ext}")
}

fn download_uv(dest: &Path) -> Result<()> {
    let url = uv_download_url();
    let dl_bar = spinner(&format!("Downloading uv {} ...", UV_VERSION));

    let bytes = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()?
        .get(&url)
        .send()
        .with_context(|| format!("GET {}", url))?
        .error_for_status()
        .with_context(|| format!("HTTP error fetching {}", url))?
        .bytes()
        .context("Reading uv download body")?;

    dl_bar.finish_with_message(format!(
        "{} Downloaded uv ({:.1} MB)",
        "✓".green(),
        bytes.len() as f64 / 1_048_576.0
    ));

    let ex_bar = spinner("Extracting uv...");
    if url.ends_with(".zip") {
        extract_uv_zip(&bytes, dest)?;
    } else {
        extract_uv_targz(&bytes, dest)?;
    }
    ex_bar.finish();
    app_log::push(format!(
        "{} uv extracted to {}",
        "✓".green(),
        dest.display()
    ));
    Ok(())
}

fn extract_uv_targz(bytes: &[u8], dest: &Path) -> Result<()> {
    let gz = GzDecoder::new(std::io::Cursor::new(bytes));
    let mut archive = Archive::new(gz);
    let uv_name = exe("uv");

    let mut found = false;
    for entry in archive.entries().context("Reading tar archive")? {
        let mut entry = entry.context("Reading tar entry")?;
        let path = entry.path().context("Reading entry path")?.to_path_buf();
        let fname = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if fname.as_deref() == Some(&uv_name) && !path.to_string_lossy().contains("uvx") {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .context("Extracting uv binary")?;
            fs::write(dest, &buf).context("Writing uv binary to disk")?;
            set_executable(dest)?;
            found = true;
            break;
        }
    }
    if !found {
        bail!("Could not find `uv` binary inside the downloaded archive");
    }
    Ok(())
}

fn extract_uv_zip(bytes: &[u8], dest: &Path) -> Result<()> {
    use std::io::Cursor;
    use zip::ZipArchive;

    let cursor = Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor).context("Opening zip archive")?;
    let uv_name = exe("uv");

    let mut found = false;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).context("Reading zip entry")?;
        let name = file.name().to_string();
        // Match "uv.exe" but not "uvx.exe"
        if name.ends_with(&uv_name) && !name.contains("uvx") {
            let mut buf = Vec::new();
            file.read_to_end(&mut buf).context("Extracting uv binary")?;
            fs::write(dest, &buf).context("Writing uv binary to disk")?;
            set_executable(dest)?;
            found = true;
            break;
        }
    }
    if !found {
        bail!("Could not find `{}` inside the downloaded zip", uv_name);
    }
    Ok(())
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms)?;
    Ok(())
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> Result<()> {
    Ok(()) // Windows uses file extensions, not permission bits
}

// ---------------------------------------------------------------------------
// llama-server install
// ---------------------------------------------------------------------------

/// Platform-specific substring used to select the right GitHub release asset.
/// Prefers CPU builds for maximum compatibility; GPU variants can be installed
/// manually and placed in `{data_dir}/bin/` to override.
fn llama_server_asset_pattern() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "win-avx2-x64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-x64"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "ubuntu-x64"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "ubuntu-arm64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
    )))]
    {
        "unknown-platform"
    }
}

/// Query the GitHub releases API and return `(download_url, asset_filename)`
/// for the current platform's llama-server binary.
pub fn fetch_llama_server_asset_url() -> Result<(String, String)> {
    fetch_llama_server_asset_url_from("https://api.github.com")
}

pub(crate) fn fetch_llama_server_asset_url_from(api_base: &str) -> Result<(String, String)> {
    let url = format!("{api_base}/repos/ggml-org/llama.cpp/releases/latest");
    let json: serde_json::Value = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("llm-manager/", env!("CARGO_PKG_VERSION")))
        .build()?
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .with_context(|| format!("GET {url}"))?
        .error_for_status()
        .with_context(|| format!("GitHub API error for {url}"))?
        .json()
        .context("Parsing GitHub release JSON")?;

    let pattern = llama_server_asset_pattern();
    let assets = json
        .get("assets")
        .and_then(|a| a.as_array())
        .ok_or_else(|| anyhow::anyhow!("No 'assets' array in GitHub release response"))?;

    for asset in assets {
        let name = asset.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let dl_url = asset
            .get("browser_download_url")
            .and_then(|u| u.as_str())
            .unwrap_or("");
        // Skip CUDA runtime redistributable packages; we only want the main binary archive
        if name.contains(pattern) && !name.contains("cudart") {
            return Ok((dl_url.to_string(), name.to_string()));
        }
    }

    anyhow::bail!(
        "No llama.cpp release asset found for platform pattern '{pattern}'. \
         Visit https://github.com/ggml-org/llama.cpp/releases to download manually \
         and place llama-server in {}/bin/.",
        data_dir().display()
    )
}

/// Download the latest llama-server binary for this platform and install it
/// to `{data_dir}/bin/llama-server[.exe]`.  Progress lines are sent to `log`.
pub fn install_llama_server_logged<F>(log: &F) -> Result<()>
where
    F: Fn(String),
{
    log("Fetching latest llama.cpp release info…".to_string());
    let (asset_url, asset_name) = fetch_llama_server_asset_url()?;
    log(format!("Downloading {asset_name}…"));

    let bytes = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(300))
        .user_agent(concat!("llm-manager/", env!("CARGO_PKG_VERSION")))
        .build()?
        .get(&asset_url)
        .send()
        .with_context(|| format!("GET {asset_url}"))?
        .error_for_status()?
        .bytes()
        .context("Reading llama.cpp download body")?;

    log(format!(
        "Downloaded {:.1} MB — extracting llama-server…",
        bytes.len() as f64 / 1_048_576.0
    ));

    let dest_dir = data_dir().join("bin");
    fs::create_dir_all(&dest_dir).context("Creating bin directory")?;
    let dest = dest_dir.join(exe("llama-server"));

    if asset_name.ends_with(".zip") {
        extract_binary_from_zip(&bytes, exe("llama-server"), &dest)?;
    } else {
        extract_binary_from_targz(&bytes, exe("llama-server"), &dest)?;
    }

    log(format!("✓ llama-server installed to {}", dest.display()));
    Ok(())
}

fn extract_binary_from_zip(bytes: &[u8], target_name: String, dest: &Path) -> Result<()> {
    use zip::ZipArchive;
    let cursor = std::io::Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor).context("Opening ZIP archive")?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).context("Reading ZIP entry")?;
        let name = file.name().to_string();
        if name.ends_with(&target_name) {
            let mut buf = Vec::new();
            file.read_to_end(&mut buf).context("Extracting binary")?;
            fs::write(dest, &buf).context("Writing binary to disk")?;
            set_executable(dest)?;
            return Ok(());
        }
    }
    anyhow::bail!("{target_name} not found inside ZIP archive")
}

fn extract_binary_from_targz(bytes: &[u8], target_name: String, dest: &Path) -> Result<()> {
    let gz = GzDecoder::new(std::io::Cursor::new(bytes));
    let mut archive = Archive::new(gz);
    for entry in archive.entries().context("Reading tar archive")? {
        let mut entry = entry.context("Reading tar entry")?;
        let path = entry.path().context("Reading entry path")?.to_path_buf();
        let fname = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if fname == target_name {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .context("Extracting binary from tar")?;
            fs::write(dest, &buf).context("Writing binary to disk")?;
            set_executable(dest)?;
            return Ok(());
        }
    }
    anyhow::bail!("{target_name} not found inside tar.gz archive")
}

// ---------------------------------------------------------------------------
// Internals — venv + litellm install (CLI path)
// ---------------------------------------------------------------------------

fn create_venv(uv: &Path) -> Result<()> {
    let venv = venv_dir();
    if venv.exists() {
        fs::remove_dir_all(&venv).context("Removing existing venv")?;
    }

    let venv_bar = spinner("Creating Python virtual environment...");
    let mut cmd = Command::new(uv);
    cmd.args(["venv", venv.to_str().unwrap()]);
    no_window(&mut cmd);
    let status = cmd.status().context("Running `uv venv`")?;

    venv_bar.finish();
    if !status.success() {
        bail!("`uv venv` failed with exit code {:?}", status.code());
    }
    app_log::push(format!("{} Virtual environment created.", "✓".green()));
    Ok(())
}

fn install_litellm(uv: &Path) -> Result<()> {
    app_log::push(format!(
        "{} Installing LiteLLM (this may take a minute)...",
        "→".blue().bold()
    ));

    let mut cmd = Command::new(uv);
    cmd.args([
        "pip",
        "install",
        "--python",
        venv_python().to_str().unwrap(),
        "litellm[proxy]",
        "prisma",
    ]);
    no_window(&mut cmd);
    let status = cmd
        .status()
        .context("Running `uv pip install litellm[proxy] prisma`")?;

    if !status.success() {
        bail!(
            "`uv pip install litellm[proxy] prisma` failed with exit code {:?}",
            status.code()
        );
    }
    app_log::push(format!("{} LiteLLM + Prisma installed.", "✓".green()));

    let schema = prisma_schema_path();
    if schema.exists() {
        app_log::push(format!("{} Generating Prisma client...", "→".blue().bold()));
        let schema_dir = schema.parent().unwrap();
        let prisma_bin = venv_bin_dir().join(exe("prisma"));
        let path_env = prepend_venv_to_path();
        let mut cmd = Command::new(&prisma_bin);
        cmd.arg("generate")
            .arg("--schema")
            .arg(&schema)
            .current_dir(schema_dir)
            .env("PATH", &path_env);
        no_window(&mut cmd);
        let status = cmd.status().context("Running `prisma generate`")?;
        if status.success() {
            app_log::push(format!("{} Prisma client generated.", "✓".green()));
        } else {
            app_log::push(format!(
                "{} `prisma generate` failed (exit {:?}) — DB admin UI won't work, API is fine.",
                "!".yellow(),
                status.code()
            ));
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Internals — Ollama
// ---------------------------------------------------------------------------

pub fn ollama_installed() -> bool {
    let mut cmd = Command::new(ollama_cmd());
    cmd.arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    no_window(&mut cmd);
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

fn ollama_cmd() -> &'static str {
    if cfg!(windows) {
        "ollama.exe"
    } else {
        "ollama"
    }
}

/// Install Ollama and forward all subprocess output to `log` / the GUI
/// console.  Works on Windows (winget → direct download fallback) and Unix
/// (install.sh via sh).
fn install_ollama_logged<F>(
    stdin_slot: &Arc<Mutex<Option<SyncSender<String>>>>,
    log: &F,
) -> Result<()>
where
    F: Fn(String) + Send + Clone + 'static,
{
    if cfg!(windows) {
        install_ollama_windows_logged(stdin_slot, log)
    } else {
        install_ollama_unix_logged(stdin_slot, log)
    }
}

#[cfg(windows)]
fn install_ollama_windows_logged<F>(
    stdin_slot: &Arc<Mutex<Option<SyncSender<String>>>>,
    log: &F,
) -> Result<()>
where
    F: Fn(String) + Send + Clone + 'static,
{
    // ── winget (Windows 10/11 with App Installer) ──────────────────────────
    // --accept-source-agreements: suppress the interactive Microsoft Store
    // source licence dialog that `--silent` alone does NOT suppress.
    // --accept-package-agreements: suppress any per-package EULA.
    log("Trying winget…".to_string());
    let mut cmd = Command::new("winget");
    cmd.args([
        "install",
        "--id",
        "Ollama.Ollama",
        "-e",
        "--silent",
        "--accept-source-agreements",
        "--accept-package-agreements",
    ]);
    match spawn_logged_cmd(&mut cmd, stdin_slot, log) {
        Ok(s) if s.success() => return Ok(()),
        Ok(s) => log(format!(
            "winget exited {:?} — falling back to direct download",
            s.code()
        )),
        Err(e) => log(format!(
            "winget unavailable ({e}) — falling back to direct download"
        )),
    }

    // ── Direct download fallback ───────────────────────────────────────────
    log("Downloading OllamaSetup.exe…".to_string());
    let bytes = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()?
        .get("https://ollama.com/download/OllamaSetup.exe")
        .send()
        .context("Downloading OllamaSetup.exe")?
        .error_for_status()
        .context("OllamaSetup.exe download failed")?
        .bytes()
        .context("Reading OllamaSetup.exe")?;

    log(format!(
        "Downloaded OllamaSetup.exe ({:.1} MB) — running silent installer…",
        bytes.len() as f64 / 1_048_576.0
    ));
    let tmp = std::env::temp_dir().join("OllamaSetup.exe");
    fs::write(&tmp, &bytes).context("Writing OllamaSetup.exe")?;

    // /S = NSIS silent install; installer has no useful stdout, so inherit.
    let mut cmd = Command::new(&tmp);
    cmd.arg("/S");
    no_window(&mut cmd);
    let status = cmd.status().context("Running OllamaSetup.exe")?;
    if !status.success() {
        bail!("OllamaSetup.exe exited {:?}", status.code());
    }
    Ok(())
}

#[cfg(not(windows))]
fn install_ollama_windows_logged<F>(
    _stdin_slot: &Arc<Mutex<Option<SyncSender<String>>>>,
    _log: &F,
) -> Result<()>
where
    F: Fn(String) + Send + Clone + 'static,
{
    bail!("Windows Ollama install called on non-Windows platform");
}

#[cfg(unix)]
fn install_ollama_unix_logged<F>(
    stdin_slot: &Arc<Mutex<Option<SyncSender<String>>>>,
    log: &F,
) -> Result<()>
where
    F: Fn(String) + Send + Clone + 'static,
{
    // Download install.sh into a temp file (we can't pipe it via stdin
    // because spawn_logged_cmd takes over stdin for the GUI input bar).
    log("Downloading Ollama install.sh…".to_string());
    let script = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?
        .get("https://ollama.com/install.sh")
        .send()
        .context("Downloading Ollama install script")?
        .error_for_status()
        .context("Ollama install script returned error")?
        .text()
        .context("Reading Ollama install script")?;

    let tmp = std::env::temp_dir().join("ollama_install.sh");
    fs::write(&tmp, &script).context("Writing ollama_install.sh")?;
    set_executable(&tmp)?;

    log("Running Ollama install.sh…".to_string());
    let mut cmd = Command::new("sh");
    cmd.arg(&tmp);
    let s = spawn_logged_cmd(&mut cmd, stdin_slot, log).context("Running Ollama install script")?;
    let _ = fs::remove_file(&tmp);
    if !s.success() {
        bail!("Ollama install script exited {:?}", s.code());
    }
    Ok(())
}

#[cfg(not(unix))]
fn install_ollama_unix_logged<F>(
    _stdin_slot: &Arc<Mutex<Option<SyncSender<String>>>>,
    _log: &F,
) -> Result<()>
where
    F: Fn(String) + Send + Clone + 'static,
{
    bail!("Unix Ollama install called on non-Unix platform");
}

/// CLI version — prints status but does not fail if Ollama install fails.
fn ensure_ollama_cli() {
    if ollama_installed() {
        app_log::push(format!("{} Ollama already installed.", "✓".green()));
        return;
    }
    app_log::push(format!("{} Installing Ollama...", "→".blue().bold()));
    let stdin_slot = Arc::new(Mutex::new(None::<SyncSender<String>>));
    match install_ollama_logged(&stdin_slot, &|msg: String| app_log::push(msg)) {
        Ok(()) => app_log::push(format!("{} Ollama installed.", "✓".green())),
        Err(e) => app_log::push(format!(
            "{} Ollama install failed: {e}\n  Install manually from https://ollama.com",
            "!".yellow()
        )),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_llama_server_asset_url_finds_platform_asset() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("GET", "/repos/ggml-org/llama.cpp/releases/latest")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                r#"{
                "assets": [
                    {"name":"llama-b9999-bin-win-avx2-x64.zip","browser_download_url":"https://example.com/win.zip"},
                    {"name":"llama-b9999-bin-macos-arm64.zip","browser_download_url":"https://example.com/mac-arm.zip"},
                    {"name":"llama-b9999-bin-macos-x64.zip","browser_download_url":"https://example.com/mac-x64.zip"},
                    {"name":"llama-b9999-bin-ubuntu-x64.tar.gz","browser_download_url":"https://example.com/linux.tar.gz"},
                    {"name":"llama-b9999-bin-ubuntu-arm64.tar.gz","browser_download_url":"https://example.com/linux-arm.tar.gz"},
                    {"name":"cudart-llama-b9999-bin-win-cuda-x64.zip","browser_download_url":"https://example.com/cudart.zip"}
                ]
            }"#,
            )
            .create();

        let result = fetch_llama_server_asset_url_from(&server.url());
        assert!(
            result.is_ok(),
            "Expected a matching asset on this platform: {:?}",
            result.err()
        );
        let (url, name) = result.unwrap();
        assert!(!url.is_empty(), "download URL must not be empty");
        assert!(name.contains("llama-b9999"), "expected versioned asset name, got: {name}");
        // cudart-only packages must be excluded
        assert!(!name.contains("cudart"), "cudart-only package must be skipped");
    }

    #[test]
    fn fetch_llama_server_asset_url_fails_on_empty_assets() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("GET", "/repos/ggml-org/llama.cpp/releases/latest")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"assets": []}"#)
            .create();

        let result = fetch_llama_server_asset_url_from(&server.url());
        assert!(result.is_err(), "Empty assets list should return an error");
    }

    /// A nonexistent binary path must produce is_ok=false and an empty version.
    #[test]
    fn llama_server_missing_binary_not_ok() {
        let version = version_of(
            &std::path::PathBuf::from("this-binary-does-not-exist-xyzzy-42"),
            "--version",
        );
        assert!(version.is_empty());
        let info = ComponentInfo {
            is_ok: !version.is_empty(),
            version,
        };
        assert!(!info.is_ok);
    }

    /// On any system, is_ok must be true if and only if version is non-empty.
    /// Validates the core invariant of check_llama_server_component without
    /// requiring llama-server to actually be installed.
    #[test]
    fn llama_server_component_is_ok_iff_version_nonempty() {
        let info = check_llama_server_component();
        assert_eq!(
            info.is_ok,
            !info.version.is_empty(),
            "is_ok must match whether version string is non-empty"
        );
    }
}

// ---------------------------------------------------------------------------
// Internals — spinner helper
// ---------------------------------------------------------------------------

fn spinner(msg: &str) -> ProgressBar {
    let pb = ProgressBar::new_spinner();
    pb.set_style(
        ProgressStyle::default_spinner()
            .tick_strings(&["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"])
            .template("{spinner:.blue} {msg}")
            .unwrap(),
    );
    pb.set_message(msg.to_string());
    pb.enable_steady_tick(Duration::from_millis(80));
    pb
}
