use anyhow::{bail, Context, Result};
use colored::Colorize;
use flate2::read::GzDecoder;
use indicatif::{ProgressBar, ProgressStyle};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use tar::Archive;

use crate::config::{data_dir, exe, venv_bin_dir, venv_dir};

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
        println!(
            "{} LiteLLM environment already set up at {}",
            "✓".green().bold(),
            venv_dir().display()
        );
        println!("  Run {} to reinstall.", "`llm-manager setup --force`".cyan());
        return Ok(());
    }

    println!(
        "{} Setting up LiteLLM environment...",
        "→".blue().bold()
    );

    fs::create_dir_all(data_dir())?;

    let uv_path = ensure_uv()?;
    create_venv(&uv_path)?;
    install_litellm(&uv_path)?;
    ensure_ollama_cli();

    println!(
        "\n{} Setup complete. Run {} to start LiteLLM.",
        "✓".green().bold(),
        "`llm-manager start`".cyan()
    );
    Ok(())
}

/// Setup variant for the GUI: calls `log` at each step so the UI can display progress.
pub fn run_setup_logged<F: Fn(&str)>(force: bool, log: F) -> Result<()> {
    if is_ready() && !force {
        log("Already set up — use force to reinstall.");
        return Ok(());
    }

    fs::create_dir_all(data_dir())?;

    log("Downloading uv package manager...");
    let uv_path = ensure_uv().map_err(|e| {
        log(&format!("✗ Failed to download uv: {e}"));
        e
    })?;
    log("✓ uv ready");

    let venv = venv_dir();
    if venv.exists() {
        log("Removing existing virtual environment...");
        fs::remove_dir_all(&venv).context("Removing existing venv")?;
    }

    log("Creating Python virtual environment...");
    let status = Command::new(&uv_path)
        .args(["venv", venv.to_str().unwrap()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("Running `uv venv`")?;
    if !status.success() {
        let msg = format!("`uv venv` failed with exit {:?}", status.code());
        log(&format!("✗ {msg}"));
        bail!(msg);
    }
    log("✓ Virtual environment created");

    log("Installing LiteLLM + Prisma — this may take a few minutes...");
    let python_path = venv_bin_dir().join(exe("python"));
    let status = Command::new(&uv_path)
        .args([
            "pip",
            "install",
            "--python",
            python_path.to_str().unwrap(),
            "litellm[proxy]",
            "prisma",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("Running `uv pip install litellm[proxy] prisma`")?;
    if !status.success() {
        let msg = format!("`uv pip install` failed with exit {:?}", status.code());
        log(&format!("✗ {msg}"));
        bail!(msg);
    }
    log("✓ LiteLLM + Prisma installed");

    // Generate Prisma client binaries (needed for DB/UI support)
    let schema = prisma_schema_path();
    if schema.exists() {
        log("Generating Prisma client (one-time download)...");
        let schema_dir = schema.parent().unwrap();
        let prisma_bin = venv_bin_dir().join(exe("prisma"));
        let path_env = prepend_venv_to_path();
        let status = Command::new(&prisma_bin)
            .arg("generate")
            .arg("--schema")
            .arg(&schema)
            .current_dir(schema_dir)
            .env("PATH", &path_env)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("Running `prisma generate`")?;
        if status.success() {
            log("✓ Prisma client generated");
        } else {
            log("! prisma generate failed — API works, but DB admin UI won't be available");
        }
    }

    log("Checking Ollama installation...");
    if ollama_installed() {
        log("✓ Ollama already installed");
    } else {
        log("Installing Ollama...");
        match install_ollama_silent() {
            Ok(()) => log("✓ Ollama installed"),
            Err(e) => log(&format!(
                "! Ollama install failed: {e} — install manually from https://ollama.com"
            )),
        }
    }

    Ok(())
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
    py_lib
        .join("litellm")
        .join("proxy")
        .join("schema.prisma")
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
    format!(
        "https://github.com/astral-sh/uv/releases/download/{UV_VERSION}/uv-{target}.{ext}"
    )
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
    println!("{} uv extracted to {}", "✓".green(), dest.display());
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
            entry.read_to_end(&mut buf).context("Extracting uv binary")?;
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
// Internals — venv + litellm install (CLI path)
// ---------------------------------------------------------------------------

fn create_venv(uv: &Path) -> Result<()> {
    let venv = venv_dir();
    if venv.exists() {
        fs::remove_dir_all(&venv).context("Removing existing venv")?;
    }

    let venv_bar = spinner("Creating Python virtual environment...");
    let status = Command::new(uv)
        .args(["venv", venv.to_str().unwrap()])
        .status()
        .context("Running `uv venv`")?;

    venv_bar.finish();
    if !status.success() {
        bail!("`uv venv` failed with exit code {:?}", status.code());
    }
    println!("{} Virtual environment created.", "✓".green());
    Ok(())
}

fn install_litellm(uv: &Path) -> Result<()> {
    println!(
        "{} Installing LiteLLM (this may take a minute)...",
        "→".blue().bold()
    );

    let status = Command::new(uv)
        .args([
            "pip",
            "install",
            "--python",
            venv_python().to_str().unwrap(),
            "litellm[proxy]",
            "prisma",
        ])
        .status()
        .context("Running `uv pip install litellm[proxy] prisma`")?;

    if !status.success() {
        bail!(
            "`uv pip install litellm[proxy] prisma` failed with exit code {:?}",
            status.code()
        );
    }
    println!("{} LiteLLM + Prisma installed.", "✓".green());

    let schema = prisma_schema_path();
    if schema.exists() {
        println!("{} Generating Prisma client...", "→".blue().bold());
        let schema_dir = schema.parent().unwrap();
        let prisma_bin = venv_bin_dir().join(exe("prisma"));
        let path_env = prepend_venv_to_path();
        let status = Command::new(&prisma_bin)
            .arg("generate")
            .arg("--schema")
            .arg(&schema)
            .current_dir(schema_dir)
            .env("PATH", &path_env)
            .status()
            .context("Running `prisma generate`")?;
        if status.success() {
            println!("{} Prisma client generated.", "✓".green());
        } else {
            println!(
                "{} `prisma generate` failed (exit {:?}) — DB admin UI won't work, API is fine.",
                "!".yellow(),
                status.code()
            );
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Internals — Ollama
// ---------------------------------------------------------------------------

pub fn ollama_installed() -> bool {
    Command::new(ollama_cmd())
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn ollama_cmd() -> &'static str {
    if cfg!(windows) { "ollama.exe" } else { "ollama" }
}

fn install_ollama_silent() -> Result<()> {
    if cfg!(windows) {
        install_ollama_windows()
    } else {
        install_ollama_unix()
    }
}

#[cfg(unix)]
fn install_ollama_unix() -> Result<()> {
    // Download install.sh and pipe to sh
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

    let mut child = Command::new("sh")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Spawning sh for Ollama install")?;

    use std::io::Write;
    if let Some(stdin) = child.stdin.take() {
        let mut stdin = stdin;
        stdin
            .write_all(script.as_bytes())
            .context("Writing install script to sh")?;
    }

    let status = child.wait().context("Waiting for Ollama install")?;
    if !status.success() {
        bail!("Ollama install script exited {:?}", status.code());
    }
    Ok(())
}

#[cfg(not(unix))]
fn install_ollama_unix() -> Result<()> {
    bail!("Unix Ollama install called on non-Unix platform");
}

#[cfg(windows)]
fn install_ollama_windows() -> Result<()> {
    // Try winget first (available on Windows 10/11 with App Installer)
    let winget = Command::new("winget")
        .args(["install", "--id", "Ollama.Ollama", "-e", "--silent"])
        .status();

    match winget {
        Ok(s) if s.success() => return Ok(()),
        _ => {}
    }

    // Fall back to downloading the installer and running it silently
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

    let tmp = std::env::temp_dir().join("OllamaSetup.exe");
    fs::write(&tmp, &bytes).context("Writing OllamaSetup.exe")?;

    let status = Command::new(&tmp)
        .arg("/S") // silent install
        .status()
        .context("Running OllamaSetup.exe")?;

    if !status.success() {
        bail!("OllamaSetup.exe exited {:?}", status.code());
    }
    Ok(())
}

#[cfg(not(windows))]
fn install_ollama_windows() -> Result<()> {
    bail!("Windows Ollama install called on non-Windows platform");
}

/// CLI version — prints status but does not fail if Ollama install fails.
fn ensure_ollama_cli() {
    if ollama_installed() {
        println!("{} Ollama already installed.", "✓".green());
        return;
    }
    println!("{} Installing Ollama...", "→".blue().bold());
    match install_ollama_silent() {
        Ok(()) => println!("{} Ollama installed.", "✓".green()),
        Err(e) => println!(
            "{} Ollama install failed: {e}\n  Install manually from https://ollama.com",
            "!".yellow()
        ),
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
