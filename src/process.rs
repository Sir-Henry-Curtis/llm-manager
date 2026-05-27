use anyhow::{bail, Context, Result};
use colored::Colorize;
use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use crate::config::{
    effective_db_url, exe, generate_litellm_yaml, litellm_config_path, pid_file_path,
    venv_bin_dir, AppConfig,
};
use crate::health;
use crate::setup::{prepend_venv_to_path, prisma_schema_path};

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Write the litellm config YAML and spawn the litellm process.
pub fn start(cfg: &AppConfig, follow_logs: bool) -> Result<()> {
    if let Some(pid) = read_pid() {
        if process_alive(pid) {
            println!(
                "{} LiteLLM is already running (PID {}).",
                "!".yellow().bold(),
                pid
            );
            println!(
                "  Listening on http://{}:{}",
                cfg.server.host, cfg.server.port
            );
            return Ok(());
        }
        let _ = fs::remove_file(pid_file_path());
    }

    // Write fresh litellm config
    let yaml = generate_litellm_yaml(cfg)?;
    let yaml_path = litellm_config_path();
    if let Some(p) = yaml_path.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(&yaml_path, &yaml)?;

    // Apply Prisma schema when a database is configured (idempotent)
    if let Some(db_url) = effective_db_url(&cfg.server) {
        run_prisma_db_push(&db_url);
    }

    let litellm_bin = venv_bin_dir().join(exe("litellm"));
    if !litellm_bin.exists() {
        bail!(
            "LiteLLM not found at {}. Run `llm-manager setup` first.",
            litellm_bin.display()
        );
    }

    println!(
        "{} Starting LiteLLM on {}:{}...",
        "→".blue().bold(),
        cfg.server.host,
        cfg.server.port
    );

    let stdout = if follow_logs {
        Stdio::inherit()
    } else {
        Stdio::from(
            fs::File::create(log_path()).context("Creating LiteLLM log file")?,
        )
    };
    let stderr = if follow_logs {
        Stdio::inherit()
    } else {
        Stdio::from(
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_path())
                .context("Opening LiteLLM log file for stderr")?,
        )
    };

    let mut cmd = Command::new(&litellm_bin);
    cmd.args([
        "--config",
        yaml_path.to_str().unwrap(),
        "--host",
        &cfg.server.host,
        "--port",
        &cfg.server.port.to_string(),
    ]);
    // Force UTF-8 I/O regardless of system locale.
    // Without this, Python 3 on Windows defaults to cp1252 and LiteLLM's
    // startup banner (which contains characters outside that range) triggers:
    //   UnicodeEncodeError: 'charmap' codec can't encode characters …
    cmd.env("PYTHONUTF8", "1")
       .env("PYTHONIOENCODING", "utf-8");
    if let Some(db_url) = effective_db_url(&cfg.server) {
        cmd.env("DATABASE_URL", db_url);
    }
    cmd.stdout(stdout).stderr(stderr);

    let child: Child = cmd
        .spawn()
        .with_context(|| format!("Spawning {}", litellm_bin.display()))?;

    let pid = child.id();
    write_pid(pid)?;
    std::mem::forget(child);

    tracing::info!("LiteLLM started (PID {})", pid);
    println!("{} LiteLLM started (PID {}).", "✓".green().bold(), pid);

    if !follow_logs {
        std::thread::sleep(std::time::Duration::from_secs(2));
        let base_url = format!("http://{}:{}", cfg.server.host, cfg.server.port);
        match health::check_once(&base_url) {
            Ok(true) => println!("{} Listening at {}/v1", "✓".green().bold(), base_url),
            _ => println!(
                "{} Process started but health check not yet ready. Check logs: {}",
                "!".yellow(),
                log_path().display()
            ),
        }
    }

    Ok(())
}

/// Send a termination signal to the running LiteLLM process.
pub fn stop() -> Result<()> {
    match read_pid() {
        None => {
            println!("{} LiteLLM is not running (no PID file).", "!".yellow());
        }
        Some(pid) => {
            if !process_alive(pid) {
                println!("{} LiteLLM process (PID {}) is already gone.", "!".yellow(), pid);
                let _ = fs::remove_file(pid_file_path());
                return Ok(());
            }

            kill_process(pid)
                .with_context(|| format!("Terminating PID {}", pid))?;

            tracing::info!("LiteLLM stopped (PID {})", pid);
            println!("{} Terminated LiteLLM (PID {}).", "✓".green().bold(), pid);
            let _ = fs::remove_file(pid_file_path());
        }
    }
    Ok(())
}

/// Print current process status.
pub fn status(cfg: &AppConfig) -> Result<()> {
    let base_url = format!("http://{}:{}", cfg.server.host, cfg.server.port);

    match read_pid() {
        None => {
            println!("{} LiteLLM is stopped.", "●".red());
        }
        Some(pid) => {
            if process_alive(pid) {
                println!("{} LiteLLM is running (PID {}).", "●".green(), pid);
                match health::check_once(&base_url) {
                    Ok(true) => println!("  {} API ready at {}/v1", "✓".green(), base_url),
                    _ => println!("  {} API not responding yet at {}/v1", "!".yellow(), base_url),
                }
            } else {
                println!(
                    "{} LiteLLM PID {} is stale (process not found).",
                    "●".yellow(),
                    pid
                );
                let _ = fs::remove_file(pid_file_path());
            }
        }
    }

    println!("  Log file: {}", log_path().display());
    Ok(())
}

/// Restart: stop then start.
pub fn restart(cfg: &AppConfig) -> Result<()> {
    stop()?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    start(cfg, false)
}

/// Check whether a PID is alive — used by the GUI polling thread.
pub fn process_alive(pid: u32) -> bool {
    pid_alive(pid)
}

// ---------------------------------------------------------------------------
// Internals
// ---------------------------------------------------------------------------

fn log_path() -> PathBuf {
    crate::config::data_dir().join("litellm.log")
}

fn read_pid() -> Option<u32> {
    read_pid_at(&pid_file_path())
}

fn read_pid_at(path: &std::path::Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn write_pid(pid: u32) -> Result<()> {
    write_pid_at(pid, &pid_file_path())
}

fn write_pid_at(pid: u32, path: &std::path::Path) -> Result<()> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(path, pid.to_string())?;
    Ok(())
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    kill(Pid::from_raw(pid as i32), None).is_ok()
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .map(|o| {
            let out = String::from_utf8_lossy(&o.stdout);
            out.contains(&format!("\"{pid}\""))
        })
        .unwrap_or(false)
}

#[cfg(not(any(unix, windows)))]
fn pid_alive(_pid: u32) -> bool {
    false
}

#[cfg(unix)]
fn kill_process(pid: u32) -> Result<()> {
    use nix::sys::signal::{kill, Signal};
    use nix::unistd::Pid;
    kill(Pid::from_raw(pid as i32), Signal::SIGTERM)
        .with_context(|| format!("Sending SIGTERM to PID {}", pid))?;
    Ok(())
}

#[cfg(windows)]
fn kill_process(pid: u32) -> Result<()> {
    Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .status()
        .context("Running taskkill")?;
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn kill_process(_pid: u32) -> Result<()> {
    bail!("Process termination not supported on this platform");
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn pid_round_trips_through_file() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("test.pid");

        write_pid_at(12345, &path).unwrap();
        assert_eq!(read_pid_at(&path), Some(12345));
    }

    #[test]
    fn read_pid_missing_file_returns_none() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("nonexistent.pid");
        assert_eq!(read_pid_at(&path), None);
    }

    #[test]
    fn write_pid_creates_parent_directory() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("sub").join("nested").join("test.pid");

        write_pid_at(42, &path).unwrap();
        assert!(path.exists());
        assert_eq!(read_pid_at(&path), Some(42));
    }
}

/// Run `prisma db push` against the configured database.
/// Creates all tables on a fresh database; is a no-op when already up to date.
fn run_prisma_db_push(db_url: &str) {
    let prisma_bin = venv_bin_dir().join(exe("prisma"));
    let schema = prisma_schema_path();

    if !prisma_bin.exists() || !schema.exists() {
        return;
    }

    let path_env = prepend_venv_to_path();

    let status = Command::new(&prisma_bin)
        .args(["db", "push", "--skip-generate", "--schema"])
        .arg(&schema)
        .env("DATABASE_URL", db_url)
        .env("PATH", &path_env)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    match status {
        Ok(s) if s.success() => println!("{} Database schema up to date.", "✓".green()),
        Ok(s) => println!(
            "{} `prisma db push` exited {:?} — admin UI may not work.",
            "!".yellow(),
            s.code()
        ),
        Err(e) => println!("{} Could not run prisma db push: {e}", "!".yellow()),
    }
}
