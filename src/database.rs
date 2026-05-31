//! PostgreSQL availability detection, embedded install, and schema validation.
//!
//! Detection order (detect()):
//!   1. Port 5432 open                              → LocalPostgresReachable
//!   2. Embedded binaries present, port closed      → EmbeddedNotRunning
//!   3. System PostgreSQL installed, port closed    → LocalPostgresInstalledNotRunning
//!   4. Nothing found                               → Missing
//!
//! Auto-install (install_embedded_postgres(), Windows only path in practice):
//!   Download PostgreSQL 16 binaries ZIP → extract → initdb → pg_ctl start →
//!   create litellm user/db → save DATABASE_URL.

use anyhow::{Context, Result};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
}
#[cfg(not(windows))]
fn no_window(_cmd: &mut Command) {}

const PG_PORT: u16 = 5432;

// Credentials for the embedded instance — used in the saved DATABASE_URL.
const PG_SUPER: &str = "postgres";
const PG_USER: &str = "litellm";
const PG_PASS: &str = "litellm";
const PG_DB: &str = "litellm";

/// PostgreSQL 16 Windows x64 binaries ZIP (no admin rights required).
/// Version 16 is LTS, supported until November 2028.
const PG_ZIP_URL: &str =
    "https://get.enterprisedb.com/postgresql/postgresql-16.8-1-windows-x64-binaries.zip";

// ---------------------------------------------------------------------------
// Path helpers
// ---------------------------------------------------------------------------

pub fn embedded_pg_dir() -> PathBuf {
    crate::config::data_dir().join("pgsql")
}

pub fn embedded_pg_data_dir() -> PathBuf {
    crate::config::data_dir().join("pgdata")
}

fn embedded_pg_bin(name: &str) -> PathBuf {
    let bin = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    embedded_pg_dir().join("bin").join(bin)
}

pub fn embedded_pg_installed() -> bool {
    embedded_pg_bin("pg_ctl").exists()
}

fn embedded_pg_initialized() -> bool {
    embedded_pg_data_dir().join("PG_VERSION").exists()
}

pub fn embedded_db_url() -> String {
    format!("postgresql://{PG_USER}:{PG_PASS}@127.0.0.1:{PG_PORT}/{PG_DB}")
}

pub fn postgresql_download_url() -> &'static str {
    "https://www.postgresql.org/download/windows/"
}

// ---------------------------------------------------------------------------
// Detection
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Detection {
    /// PostgreSQL is accepting TCP connections on localhost:5432.
    LocalPostgresReachable,
    /// Our embedded PostgreSQL binaries are installed but the server is not running.
    EmbeddedNotRunning,
    /// System PostgreSQL appears installed but is not accepting connections.
    LocalPostgresInstalledNotRunning,
    /// No PostgreSQL found anywhere.
    Missing,
}

/// Probe PostgreSQL availability and stream status messages via `log`.
pub fn detect(log: &dyn Fn(String)) -> Detection {
    log(format!("Checking for PostgreSQL on 127.0.0.1:{PG_PORT}…"));
    if postgres_port_open() {
        log("✓ PostgreSQL is accepting connections on port 5432.".into());
        return Detection::LocalPostgresReachable;
    }

    if embedded_pg_installed() {
        log("Embedded PostgreSQL binaries found — server is not running.".into());
        return Detection::EmbeddedNotRunning;
    }

    if local_postgres_installed() {
        log("System PostgreSQL is installed but not accepting connections on port 5432.".into());
        return Detection::LocalPostgresInstalledNotRunning;
    }

    log("No PostgreSQL installation detected.".into());
    Detection::Missing
}

// ---------------------------------------------------------------------------
// Embedded PostgreSQL management
// ---------------------------------------------------------------------------

/// Download, extract, initialize, and start an embedded PostgreSQL instance.
/// Creates the `litellm` user and database. Returns the DATABASE_URL on success.
pub fn install_embedded_postgres(log: &dyn Fn(String)) -> Result<String> {
    if !embedded_pg_installed() {
        download_and_extract_pg(log)?;
    } else {
        log("PostgreSQL binaries already present — skipping download.".into());
    }

    if !embedded_pg_initialized() {
        init_pg_cluster(log)?;
    } else {
        log("PostgreSQL data cluster already initialized.".into());
    }

    start_embedded_pg(log)?;
    create_litellm_db(log)?;

    Ok(embedded_db_url())
}

/// Start the embedded PostgreSQL server (binaries and cluster must already exist).
/// Waits up to 15 s for port 5432 to open. Returns the DATABASE_URL on success.
pub fn start_embedded_postgres(log: &dyn Fn(String)) -> Result<String> {
    start_embedded_pg(log)?;
    Ok(embedded_db_url())
}

fn start_embedded_pg(log: &dyn Fn(String)) -> Result<()> {
    let data_dir = embedded_pg_data_dir();
    let pg_log = data_dir.join("pg.log");
    let pg_ctl = embedded_pg_bin("pg_ctl");

    log("Starting embedded PostgreSQL server…".into());

    let mut cmd = Command::new(&pg_ctl);
    cmd.args([
        "start",
        "-D",
        data_dir.to_str().unwrap(),
        "-l",
        pg_log.to_str().unwrap(),
        "-o",
        &format!("-p {PG_PORT}"),
        "-w",
    ])
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    no_window(&mut cmd);
    let status = cmd.status().context("Running pg_ctl start")?;

    if !status.success() {
        anyhow::bail!("pg_ctl start exited with {:?}", status.code());
    }

    log("Waiting for PostgreSQL to accept connections…".into());
    for secs in 1..=15 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if postgres_port_open() {
            log(format!("✓ PostgreSQL ready after {secs}s."));
            return Ok(());
        }
    }

    anyhow::bail!("PostgreSQL did not become ready within 15 seconds")
}

fn download_and_extract_pg(log: &dyn Fn(String)) -> Result<()> {
    let data_dir = crate::config::data_dir();
    let zip_path = data_dir.join("pgsql-binaries.zip");

    fs::create_dir_all(&data_dir).context("Creating data directory")?;

    log("Downloading PostgreSQL 16 binaries (~350 MB) from enterprisedb.com…".to_string());

    // Stream download with progress every 10 %
    let mut response = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(600))
        .build()?
        .get(PG_ZIP_URL)
        .send()
        .context("Connecting to PostgreSQL download server")?;

    if !response.status().is_success() {
        anyhow::bail!("Download failed: HTTP {}", response.status());
    }

    let total = response.content_length();
    let mut file = fs::File::create(&zip_path).context("Creating download file")?;
    let mut downloaded: u64 = 0;
    let mut last_reported_pct = 0u64;
    let mut buf = [0u8; 65_536];

    loop {
        use std::io::Read;
        let n = response.read(&mut buf).context("Reading download stream")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).context("Writing download")?;
        downloaded += n as u64;
        if let Some(t) = total {
            let pct = downloaded * 100 / t;
            if pct / 10 > last_reported_pct / 10 {
                last_reported_pct = pct;
                log(format!(
                    "  Downloading… {pct}% ({:.0} / {:.0} MB)",
                    downloaded as f64 / 1_048_576.0,
                    t as f64 / 1_048_576.0
                ));
            }
        }
    }
    drop(file);
    log(format!(
        "Download complete ({:.0} MB). Extracting…",
        downloaded as f64 / 1_048_576.0
    ));

    // Extract ZIP to data_dir (the ZIP contains a top-level `pgsql/` directory)
    let zip_file = fs::File::open(&zip_path).context("Opening ZIP")?;
    let mut archive = zip::ZipArchive::new(zip_file).context("Parsing ZIP archive")?;
    let total_entries = archive.len();

    for i in 0..total_entries {
        let mut entry = archive.by_index(i).context("Reading ZIP entry")?;
        let out_path = match entry.enclosed_name() {
            Some(p) => data_dir.join(p),
            None => continue,
        };
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out_file = fs::File::create(&out_path).context("Writing ZIP entry")?;
            std::io::copy(&mut entry, &mut out_file)?;

            // Preserve Unix executable bit
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Some(mode) = entry.unix_mode() {
                    let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(mode));
                }
            }
        }
        if i % 500 == 0 && i > 0 {
            log(format!("  Extracting… {}/{total_entries} files", i));
        }
    }

    let _ = fs::remove_file(&zip_path); // clean up after successful extraction
    log("✓ PostgreSQL binaries extracted.".into());
    Ok(())
}

fn init_pg_cluster(log: &dyn Fn(String)) -> Result<()> {
    let data_dir = embedded_pg_data_dir();
    let initdb = embedded_pg_bin("initdb");

    log(format!(
        "Initializing PostgreSQL cluster at {}…",
        data_dir.display()
    ));

    // Write a temporary superuser password file (required by --pwfile flag).
    // A random password is generated for the superuser — it is only needed
    // during initdb and is deleted immediately afterward.  The embedded
    // PostgreSQL binds to 127.0.0.1 only and is not intended for production
    // use; users needing real security should configure their own PostgreSQL
    // instance via the DATABASE_URL setting.
    let pg_init_password = crate::config::generate_api_key();
    let pw_file = crate::config::data_dir().join(".pg_pw.tmp");
    fs::write(&pw_file, &pg_init_password).context("Writing superuser password file")?;

    let mut cmd = Command::new(&initdb);
    cmd.args([
        "-D",
        data_dir.to_str().unwrap(),
        "-U",
        PG_SUPER,
        "-E",
        "UTF8",
        "--no-locale",
        "--auth=trust",
        "--pwfile",
        pw_file.to_str().unwrap(),
    ])
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    no_window(&mut cmd);
    let status = cmd.status().context("Running initdb")?;

    let _ = fs::remove_file(&pw_file);

    if !status.success() {
        anyhow::bail!("initdb exited with {:?}", status.code());
    }

    log("✓ PostgreSQL cluster initialized.".into());
    Ok(())
}

fn create_litellm_db(log: &dyn Fn(String)) -> Result<()> {
    let psql = embedded_pg_bin("psql");

    log(format!("Creating '{PG_USER}' user and '{PG_DB}' database…"));

    // Run both statements; ignore errors (user/db may already exist from a previous run)
    for sql in [
        format!("CREATE USER {PG_USER} WITH PASSWORD '{PG_PASS}';"),
        format!("CREATE DATABASE {PG_DB} OWNER {PG_USER};"),
    ] {
        let mut cmd = Command::new(&psql);
        cmd.args([
            "-h",
            "127.0.0.1",
            "-p",
            &PG_PORT.to_string(),
            "-U",
            PG_SUPER,
            "-c",
            &sql,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        no_window(&mut cmd);
        let _ = cmd.status();
    }

    // Verify the application user can connect
    let mut verify = Command::new(&psql);
    verify
        .args([
            "-h",
            "127.0.0.1",
            "-p",
            &PG_PORT.to_string(),
            "-U",
            PG_USER,
            "-d",
            PG_DB,
            "-c",
            "SELECT 1;",
        ])
        .env("PGPASSWORD", PG_PASS)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    no_window(&mut verify);
    let ok = verify.status().map(|s| s.success()).unwrap_or(false);

    if !ok {
        anyhow::bail!("Could not connect to '{PG_DB}' database as '{PG_USER}'");
    }

    log(format!("✓ Database '{PG_DB}' ready."));
    Ok(())
}

// ---------------------------------------------------------------------------
// Private helpers
// ---------------------------------------------------------------------------

/// Return true if something is accepting TCP connections on the embedded PG port.
pub fn postgres_reachable() -> bool {
    postgres_port_open()
}

fn postgres_port_open() -> bool {
    use std::net::TcpStream;
    TcpStream::connect_timeout(
        &format!("127.0.0.1:{PG_PORT}").parse().unwrap(),
        std::time::Duration::from_secs(2),
    )
    .is_ok()
}

fn local_postgres_installed() -> bool {
    command_success("psql", "--version")
        || command_success("postgres", "--version")
        || command_success("pg_isready", "--version")
        || windows_postgres_bin_exists()
}

fn command_success(name: &str, arg: &str) -> bool {
    let mut cmd = Command::new(name);
    cmd.arg(arg).stdout(Stdio::null()).stderr(Stdio::null());
    no_window(&mut cmd);
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

fn windows_postgres_bin_exists() -> bool {
    if !cfg!(windows) {
        return false;
    }
    let roots = [
        std::env::var("ProgramFiles").ok(),
        std::env::var("ProgramFiles(x86)").ok(),
    ];
    roots.into_iter().flatten().any(|root| {
        let pg_root = Path::new(&root).join("PostgreSQL");
        fs::read_dir(pg_root)
            .ok()
            .into_iter()
            .flat_map(|entries| entries.filter_map(Result::ok))
            .any(|entry| entry.path().join("bin").join("psql.exe").exists())
    })
}
