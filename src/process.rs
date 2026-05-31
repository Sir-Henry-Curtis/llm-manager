use anyhow::{bail, Context, Result};
use colored::Colorize;
use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

// On Windows, subprocesses that share the parent's console group can propagate
// Ctrl+C / CTRL_CLOSE_EVENT signals back to the GUI process.  Setting
// CREATE_NO_WINDOW detaches them from the console, preventing this.
#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
}
#[cfg(not(windows))]
fn no_window(_cmd: &mut Command) {}

use crate::app_log;
use crate::config::{
    effective_db_url, exe, generate_litellm_yaml, litellm_config_path, pid_file_path, venv_bin_dir,
    AppConfig,
};
use crate::setup::{prepend_venv_to_path, prisma_schema_path};
use crate::{database, health};

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Write the litellm config YAML and spawn the litellm process.
///
/// Database setup is NOT done here — it is handled by `ensure_database_ready`
/// which is called once at startup (from `start_startup_checks`) and after
/// repair/setup flows.  Calling it here caused spurious LiteLLM restarts
/// whenever `prisma db push` output didn't exactly match the "already in sync"
/// string, which killed a running instance mid-session.
pub fn start(cfg: &AppConfig, follow_logs: bool) -> Result<()> {
    if let Some(pid) = read_pid() {
        if process_alive(pid) {
            app_log::push(format!(
                "{} LiteLLM is already running (PID {}).",
                "!".yellow().bold(),
                pid
            ));
            app_log::push(format!(
                "  Listening on http://{}:{}",
                cfg.server.host, cfg.server.port
            ));
            return Ok(());
        }
        let _ = fs::remove_file(pid_file_path());
    }

    // Write fresh litellm config YAML (includes DATABASE_URL if configured).
    let yaml = generate_litellm_yaml(cfg)?;
    let yaml_path = litellm_config_path();
    if let Some(p) = yaml_path.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(&yaml_path, &yaml)?;

    // Apply Prisma schema if a database is configured (idempotent, non-fatal).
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

    app_log::push(format!(
        "{} Starting LiteLLM on {}:{}...",
        "→".blue().bold(),
        cfg.server.host,
        cfg.server.port
    ));

    let stdout = if follow_logs {
        Stdio::inherit()
    } else {
        Stdio::from(fs::File::create(log_path()).context("Creating LiteLLM log file")?)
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
    cmd.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    if let Some(db_url) = effective_db_url(&cfg.server) {
        cmd.env("DATABASE_URL", &db_url);
        // On Windows, os.kill(pid, 0) sends CTRL_C_EVENT rather than checking
        // liveness (unlike POSIX kill-0).  LiteLLM's Prisma engine watchdog
        // polls the engine PID this way every second, which terminates the
        // query-engine process and triggers a cascade that shuts down the proxy.
        // Disabling the watchdog avoids this on Windows without affecting
        // database functionality.
        #[cfg(windows)]
        cmd.env("PRISMA_HEALTH_WATCHDOG_ENABLED", "false");
    }
    cmd.stdout(stdout).stderr(stderr);
    no_window(&mut cmd);

    let child: Child = cmd
        .spawn()
        .with_context(|| format!("Spawning {}", litellm_bin.display()))?;

    let pid = child.id();
    write_pid(pid)?;
    std::mem::forget(child);

    tracing::info!("LiteLLM started (PID {})", pid);
    app_log::push(format!(
        "{} LiteLLM started (PID {}).",
        "✓".green().bold(),
        pid
    ));

    if !follow_logs {
        // When a database is configured, LiteLLM takes longer to start because
        // the Prisma client connects to PostgreSQL during startup.
        let startup_wait = if effective_db_url(&cfg.server).is_some() {
            5
        } else {
            2
        };
        std::thread::sleep(std::time::Duration::from_secs(startup_wait));
        let base_url = format!("http://{}:{}", cfg.server.host, cfg.server.port);
        match health::check_once(&base_url) {
            Ok(true) => app_log::push(format!(
                "{} Listening at {}/v1",
                "✓".green().bold(),
                base_url
            )),
            _ => app_log::push(format!(
                "{} Process started but health check not yet ready. Check logs: {}",
                "!".yellow(),
                log_path().display()
            )),
        }
    }

    Ok(())
}

/// Ensure LiteLLM has a reachable PostgreSQL database with the expected schema.
///
/// Called from `start_startup_checks` (GUI startup) and `prepare_database_after_setup`
/// (CLI setup / repair flows).  NOT called from `start()` — see that function's
/// doc comment for why.
pub fn ensure_database_ready(cfg: &mut AppConfig) -> Result<()> {
    // If a URL is configured but the server isn't accepting connections and our
    // embedded binaries are present, restart the embedded server.
    if effective_db_url(&cfg.server).is_some()
        && !database::postgres_reachable()
        && database::embedded_pg_installed()
    {
        app_log::push(format!(
            "{} Embedded PostgreSQL is not running — starting it…",
            "→".blue().bold()
        ));
        database::start_embedded_postgres(&|msg: String| app_log::push(msg))?;
    }

    if effective_db_url(&cfg.server).is_none() {
        let log = |msg: String| app_log::push(msg);

        app_log::push(format!(
            "{} No DATABASE_URL — setting up PostgreSQL automatically…",
            "→".blue().bold()
        ));

        let url = match database::detect(&log) {
            database::Detection::LocalPostgresReachable => {
                app_log::push("✓ PostgreSQL found on port 5432 — saving connection URL.");
                database::embedded_db_url()
            }
            database::Detection::EmbeddedNotRunning => {
                app_log::push("Starting embedded PostgreSQL…");
                database::start_embedded_postgres(&log)?
            }
            database::Detection::LocalPostgresInstalledNotRunning => {
                anyhow::bail!(
                    "PostgreSQL is installed but not accepting connections on localhost:5432. \
                     Please start your PostgreSQL service and try again, or click \
                     'Set up PostgreSQL' in Settings → Server."
                );
            }
            database::Detection::Missing => {
                app_log::push(
                    "PostgreSQL not found — downloading and installing embedded PostgreSQL \
                     (~350 MB). This may take a few minutes…",
                );
                database::install_embedded_postgres(&log)?
            }
        };

        cfg.server.database_url = Some(url);
        cfg.save(&crate::config::config_path())
            .context("Saving DATABASE_URL after PostgreSQL auto-setup")?;
    }

    // Apply Prisma schema (idempotent — no-op when already up to date).
    if let Some(db_url) = effective_db_url(&cfg.server) {
        if let Err(e) = run_prisma_db_push_checked(&db_url) {
            app_log::push(format!("{} DATABASE_URL is not usable: {e}", "!".yellow()));
            return Err(e).context(
                "PostgreSQL connection failed. Check that the server is running, \
                 credentials are correct, and the database exists.",
            );
        }

        // Generate the Prisma Python client from the LiteLLM schema.
        run_prisma_generate();
    }

    Ok(())
}

/// Send a termination signal to the running LiteLLM process.
pub fn stop() -> Result<()> {
    match read_pid() {
        None => {
            app_log::push(format!(
                "{} LiteLLM is not running (no PID file).",
                "!".yellow()
            ));
        }
        Some(pid) => {
            if !process_alive(pid) {
                app_log::push(format!(
                    "{} LiteLLM process (PID {}) is already gone.",
                    "!".yellow(),
                    pid
                ));
                let _ = fs::remove_file(pid_file_path());
                return Ok(());
            }

            kill_process(pid).with_context(|| format!("Terminating PID {}", pid))?;

            tracing::info!("LiteLLM stopped (PID {})", pid);
            app_log::push(format!(
                "{} Terminated LiteLLM (PID {}).",
                "✓".green().bold(),
                pid
            ));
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
            app_log::push(format!("{} LiteLLM is stopped.", "●".red()));
        }
        Some(pid) => {
            if process_alive(pid) {
                app_log::push(format!("{} LiteLLM is running (PID {}).", "●".green(), pid));
                match health::check_once(&base_url) {
                    Ok(true) => {
                        app_log::push(format!("  {} API ready at {}/v1", "✓".green(), base_url))
                    }
                    _ => app_log::push(format!(
                        "  {} API not responding yet at {}/v1",
                        "!".yellow(),
                        base_url
                    )),
                }
            } else {
                app_log::push(format!(
                    "{} LiteLLM PID {} is stale (process not found).",
                    "●".yellow(),
                    pid
                ));
                let _ = fs::remove_file(pid_file_path());
            }
        }
    }

    app_log::push(format!("  Log file: {}", log_path().display()));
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

/// Returns `true` if a LiteLLM PID file exists and the process is still alive.
pub fn is_running() -> bool {
    read_pid().is_some_and(process_alive)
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
    let mut cmd = Command::new("tasklist");
    cmd.args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    no_window(&mut cmd);
    cmd.output()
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
    let mut cmd = Command::new("taskkill");
    cmd.args(["/PID", &pid.to_string(), "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    no_window(&mut cmd);
    cmd.status().context("Running taskkill")?;
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn kill_process(_pid: u32) -> Result<()> {
    bail!("Process termination not supported on this platform");
}

/// Send SIGTERM (Unix) or `taskkill /F` (Windows) to the given PID.
/// Used by llama-server lifecycle management.
pub fn kill_by_pid(pid: u32) -> Result<()> {
    kill_process(pid)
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

// ---------------------------------------------------------------------------
// Prisma helpers (called from ensure_database_ready and process::start)
// ---------------------------------------------------------------------------

/// Run `prisma db push` — non-fatal version used by `start()`.
/// Logs success/failure but never aborts the start sequence.
fn run_prisma_db_push(db_url: &str) {
    if let Err(e) = run_prisma_db_push_checked(db_url) {
        app_log::push(format!(
            "{} `prisma db push` failed (admin UI may not work): {e}",
            "!".yellow()
        ));
    }
}

/// Run `prisma db push` — returns Err on failure. Used by `ensure_database_ready`.
fn run_prisma_db_push_checked(db_url: &str) -> Result<()> {
    let prisma_bin = venv_bin_dir().join(exe("prisma"));
    let schema = prisma_schema_path();

    if !prisma_bin.exists() {
        anyhow::bail!(
            "Prisma not found at {}. Run setup/repair before starting LiteLLM.",
            prisma_bin.display()
        );
    }
    if !schema.exists() {
        anyhow::bail!(
            "LiteLLM Prisma schema not found at {}. Run setup/repair before starting LiteLLM.",
            schema.display()
        );
    }

    let path_env = prepend_venv_to_path();

    let mut cmd = Command::new(&prisma_bin);
    cmd.args(["db", "push", "--skip-generate", "--schema"])
        .arg(&schema)
        .env("DATABASE_URL", db_url)
        .env("PATH", &path_env)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut cmd);
    let output = cmd.output();

    match output {
        Ok(o) if o.status.success() => {
            let stdout = String::from_utf8_lossy(&o.stdout);
            let stderr = String::from_utf8_lossy(&o.stderr);
            let combined = format!("{stdout}\n{stderr}").to_lowercase();
            if combined.contains("already in sync") || combined.contains("up to date") {
                app_log::push(format!(
                    "{} Database schema already up to date.",
                    "✓".green()
                ));
            } else {
                app_log::push(format!("{} Database schema updated.", "✓".green()));
            }
            Ok(())
        }
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr);
            anyhow::bail!(
                "`prisma db push` exited {:?}: {}",
                o.status.code(),
                redact_database_url(stderr.trim(), db_url)
            );
        }
        Err(e) => Err(e).context("Running `prisma db push`"),
    }
}

/// Run `prisma generate` to (re)create the Python client models.
/// Non-fatal: a warning is logged on failure so the caller can still start.
pub(crate) fn run_prisma_generate() {
    let prisma_bin = venv_bin_dir().join(exe("prisma"));
    let schema = prisma_schema_path();

    if !prisma_bin.exists() || !schema.exists() {
        return;
    }

    let Some(schema_dir) = schema.parent() else {
        return;
    };
    let path_env = prepend_venv_to_path();

    let mut cmd = Command::new(&prisma_bin);
    cmd.args(["generate", "--schema"])
        .arg(&schema)
        .current_dir(schema_dir)
        .env("PATH", &path_env)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut cmd);

    match cmd.output() {
        Ok(o) if o.status.success() => {
            // Log any non-empty prisma output so we can see what it generated.
            let stderr = String::from_utf8_lossy(&o.stderr);
            for line in stderr.lines().take(4) {
                if !line.trim().is_empty() {
                    app_log::push(format!("  [prisma] {line}"));
                }
            }
            app_log::push(format!("{} Prisma client generated.", "✓".green()));
        }
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr);
            app_log::push(format!(
                "{} `prisma generate` exited {:?} — admin UI may not work.",
                "!".yellow(),
                o.status.code()
            ));
            for line in stderr.lines().take(6) {
                if !line.trim().is_empty() {
                    app_log::push(format!("  {line}"));
                }
            }
        }
        Err(e) => {
            app_log::push(format!(
                "{} Could not run `prisma generate`: {e}",
                "!".yellow()
            ));
        }
    }
}

fn redact_database_url(text: &str, db_url: &str) -> String {
    if db_url.is_empty() {
        text.to_string()
    } else {
        text.replace(db_url, "[DATABASE_URL redacted]")
    }
}
