# llm-manager — Detailed Program Flow

## Overview

llm-manager is a native desktop GUI (egui/eframe) that manages a local LiteLLM proxy.
It owns the LiteLLM process lifecycle (start/stop/restart) and orchestrates the one-time
setup of the Python virtual environment, PostgreSQL database, and Prisma schema.

---

## Startup Sequence

```
main() → cmd_gui()
  │
  ├── app_log::init_gui()        channel: background threads → GUI console
  ├── init_file_logging()        tracing to rolling llm-manager.log
  ├── load_or_default()          reads config.toml → AppConfig
  ├── load_icon()                embeds artificial-intelligence.ico (Windows)
  └── eframe::run_native()
        └── LLMManagerApp::new()
              ├── GuiState::from_config()    builds initial UI state from AppConfig
              ├── gpu::detect()              queries VRAM once synchronously
              └── start_app_log_forwarder()  drains app_log channel → ConsolePane
```

The `update()` loop fires once per frame. On the first frame, one-shot background threads
are spawned (each guarded by a `bool` flag):

| Flag | Thread | Purpose |
|------|--------|---------|
| `polling_started` | `start_status_polling` | PID alive + API health + Ollama + GPU every 4 s |
| `log_tail_started` | `start_log_tail` | tails `litellm.log` → console; parses request stats |
| `startup_checks_started` | `start_startup_checks` | **component health + DB auto-setup** (see below) |
| `popular_fetch_started` | `start_popular_fetch` | fetches Ollama model registry |
| `model_tags_fetch_started` | `start_model_tags_fetch` | tags for configured models |
| `hf_popular_fetch_started` | `start_hf_popular_fetch` | popular HuggingFace GGUF models |
| `lmstudio_scan_started` | `start_lmstudio_scan` | discovers LM Studio models on disk |

---

## `start_startup_checks` — The Database Setup Thread

This is the **only** place where automatic database setup runs in the GUI flow.
It runs once, sequentially, in a single background thread.

```
Phase 1 — Component health check
  setup::component_status()
    checks: uv binary, Python venv, LiteLLM, Ollama
    → logs to console, sets GuiState::install_health

Phase 2 — Database auto-setup  (skipped if LiteLLM not installed)
  process::ensure_database_ready(&mut cfg)
    ├── If DATABASE_URL set but embedded PG not running:
    │     database::start_embedded_postgres()    restarts it
    │
    ├── If no DATABASE_URL in config:
    │     database::detect()
    │       LocalPostgresReachable   → use embedded_db_url()
    │       EmbeddedNotRunning       → start_embedded_postgres()
    │       LocalPostgresInstalledNotRunning → bail (user must start it)
    │       Missing                  → install_embedded_postgres()  (350 MB download)
    │     cfg.server.database_url = Some(url)
    │     cfg.save(config.toml)     ← persists DATABASE_URL for next app launch
    │
    └── If DATABASE_URL is now set:
          run_prisma_db_push_checked(db_url)   applies schema (idempotent)
          run_prisma_generate()                 builds Python prisma client

  → GuiState::pg_setup = Ready("PostgreSQL is ready.")
    or Failed(error_string)
```

After this thread completes, `config.toml` has a valid `database_url` and the
Prisma client is generated.  Subsequent `AppConfig::load()` calls (e.g. from
`do_start`, `do_open_admin_ui`) will see the `database_url`.

---

## LiteLLM Lifecycle — `process::start()`

**Design principle**: `start()` does NOT set up the database.  DB setup is a
one-time concern handled by `start_startup_checks`.  Coupling DB setup to every
`start()` call caused spurious LiteLLM restarts (the old `db_touched` / `stop()`
logic killed a running instance when `prisma db push` output didn't exactly match
the expected "already in sync" string).

```
process::start(cfg, follow_logs)
  │
  ├── read_pid()  →  if alive: log "already running", return Ok(())
  │
  ├── generate_litellm_yaml(cfg)   writes litellm_config.yaml
  │     includes: model_list, master_key, database_url (if set)
  │
  ├── run_prisma_db_push(db_url)   NON-FATAL — applies any schema drift
  │     only runs if DATABASE_URL is configured
  │     logs success/failure; never aborts the start sequence
  │
  ├── Command::new(litellm_bin)
  │     args: --config, --host, --port
  │     env:  PYTHONUTF8=1, PYTHONIOENCODING=utf-8, DATABASE_URL (if set)
  │     Windows: CREATE_NO_WINDOW  ← prevents Ctrl+C signal propagation to GUI
  │     stdout/stderr → litellm.log  (or inherit for --follow)
  │
  ├── write_pid(child.id())
  ├── mem::forget(child)           process continues after GUI exits
  └── 2s health check via GET /
```

### Why `no_window` on all subprocesses?

On Windows, child processes that share the parent's console group receive
`CTRL_CLOSE_EVENT` / `Ctrl+C` signals from the console. This was causing
`STATUS_CONTROL_C_EXIT` crashes in the GUI when Node.js (Prisma) or Python
(LiteLLM) processes broadcast the signal.  `CREATE_NO_WINDOW` (0x08000000)
detaches all subprocesses from the console, preventing propagation.

Applied to: LiteLLM spawn, tasklist, taskkill, pg_ctl, initdb, psql, prisma.

---

## User-Triggered Actions

### Start Server (`do_start`)
```
do_start(ctx)
  → thread::spawn
      AppConfig::load(config.toml)    fresh read, picks up DATABASE_URL
      process::start(&cfg, false)
```

### Open Admin UI (`do_open_admin_ui`)
```
do_open_admin_ui(ctx, ui_url)
  → thread::spawn
      AppConfig::load(config.toml)
      if !litellm_pid_alive:
        process::start(&cfg, false)   starts if not running
      health::wait_until_ready(20 × 500ms)
      open::that(ui_url)              opens default browser
```

### Stop Server (`do_stop`)
```
do_stop(ctx)
  → thread::spawn
      process::stop()
        taskkill /PID <pid> /F  (Windows)
        SIGTERM                 (Unix)
        removes pid file
```

### Restart Server (`do_restart`)
```
do_restart(ctx)
  → thread::spawn
      process::restart(&cfg)
        stop() + 500ms + start()
```

### Setup PostgreSQL (`do_setup_postgres`)
```
do_setup_postgres(ctx)
  → thread::spawn
      database::detect()             same detection as startup_checks
      database::install/start_embedded_postgres() if needed
      save DATABASE_URL to config.toml
      if LiteLLM was running:
        process::restart(&cfg)       picks up new DATABASE_URL
```

### Repair (`do_repair`)
```
do_repair(ctx)
  → thread::spawn
      setup::repair_missing()
        re-installs: uv, Python venv, LiteLLM+Prisma, Ollama  (only missing)
        prisma generate (if schema exists)
        process::ensure_database_ready()   applies schema
      start_component_check()              re-checks health
```

---

## Status Polling Thread

Runs every 4 seconds:

```
poll_once()
  ├── read pid file  →  process_alive(pid)  →  GuiState::litellm_pid_alive
  ├── GET /          →  api_ok              →  GuiState::litellm_api_ok
  ├── GET /ui        →  admin_ui_ok         →  GuiState::admin_ui_healthy
  ├── Ollama API     →  online + model list →  GuiState::ollama_*
  ├── gpu::detect()  →  VRAM info           →  GuiState::gpu_info
  └── sysinfo        →  CPU usage           →  GuiState::cpu_usage
```

`litellm_pid_alive` is the **authoritative** signal for whether LiteLLM is running.
It is updated every 4 seconds.  `do_open_admin_ui` reads this value — if the poll
hasn't run since LiteLLM was started, the value may be stale for up to 4 seconds.

---

## Log Tail Thread

Tails `{data_dir}/litellm.log` every 2 seconds:

```
start_log_tail()
  ├── truncates litellm.log at startup (clean console each session)
  ├── polls file for new bytes every 2s
  ├── each new line → GuiState::console.push_line()
  ├── stats::detect_ollama_error(line)  →  GuiState::ollama_error_banner
  └── stats::parse_log_line(line)       →  SQLite stats DB → GuiState::model_stats
```

---

## Data Flow: DATABASE_URL

```
First launch (no config.toml):
  start_startup_checks
    → ensure_database_ready
        → install_embedded_postgres  (or detect existing)
        → cfg.save("database_url = ...")  → config.toml

Subsequent launches (config.toml has database_url):
  start_startup_checks
    → ensure_database_ready
        → postgres_reachable()?
            no  → start_embedded_postgres
        → run_prisma_db_push  (schema already in sync, no-op)
        → run_prisma_generate (client already generated, fast)

User starts LiteLLM:
  do_start / do_open_admin_ui
    → AppConfig::load(config.toml)  ← now has database_url
    → process::start(cfg)
        → generate_litellm_yaml  ← embeds database_url in YAML
        → litellm --config ...   ← reads database_url from YAML + env
```

---

## File Locations (Windows)

| File | Path |
|------|------|
| config.toml | `%APPDATA%\llm-manager\config.toml` |
| litellm_config.yaml | `%APPDATA%\llm-manager\litellm_config.yaml` |
| litellm.log | `%APPDATA%\llm-manager\litellm.log` |
| litellm.pid | `%APPDATA%\llm-manager\litellm.pid` |
| llm-manager.log | `%APPDATA%\llm-manager\llm-manager.log` |
| llm_stats.db | `%APPDATA%\llm-manager\llm_stats.db` |
| Python venv | `%APPDATA%\llm-manager\.venv\` |
| uv binary | `%APPDATA%\llm-manager\uv.exe` |
| PostgreSQL bins | `%APPDATA%\llm-manager\pgsql\` |
| PostgreSQL data | `%APPDATA%\llm-manager\pgdata\` |

---

## Key Invariants

1. **DB setup runs exactly once per startup** — only in `start_startup_checks`, not in `process::start`.
2. **`process::start` never kills a running LiteLLM** — it returns early if the PID is alive.
3. **All subprocesses use `CREATE_NO_WINDOW`** — prevents signal propagation on Windows.
4. **`prisma db push` failures are non-fatal in `process::start`** — LiteLLM starts anyway; admin UI may be degraded.
5. **`ensure_database_ready` failures are fatal in `start_startup_checks`** — `pg_setup` is set to `Failed`, and the user sees an error. They can use Settings → Server → "Set up PostgreSQL" to retry.
