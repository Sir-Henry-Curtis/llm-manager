# Changelog

All notable changes to llm-manager are documented here.
Format: `## [version] — date` with Added / Changed / Fixed / Security sections.

---

## [1.0.0] — 2026-05-30

### Added
- Platform QA checklist (`QA.md`) covering Linux X11/Wayland, macOS Apple Silicon/Intel, and Windows 11
- Rolling 60-sample VRAM and CPU history sparklines shown inline with the resource bars in the header
- `export-docker-compose` CLI subcommand: writes `docker-compose.yml` + `litellm_config.yaml` for containerised deployment
- "Export Docker Compose" button in Settings → Advanced for GUI users
- Rustdoc on all public `AppConfig`, `ServerConfig`, `ModelConfig` structs and CLI subcommands

### Changed
- Settings → Advanced tab reorganised into OS Integration, Diagnostics, and Export sections

### Security
- Embedded PostgreSQL initdb superuser password now randomly generated instead of hardcoded `"litellm-admin"`; temp file is deleted immediately after `initdb` completes

---

## [0.15.0] — 2026-05-30

### Added
- Auto-update: `src/updater.rs` — `check_for_update()` queries GitHub releases API on startup; update banner shown in GUI when a newer version is available
- `download_and_stage()`: downloads the platform binary and verifies SHA-256 against the `SHA256SUMS` release asset
- `restart_and_apply()`: atomic `rename + exec` on Unix; PowerShell copy-and-relaunch on Windows
- `auto_check_updates: bool` in `AppConfig` (default `true`); toggle via `AppConfig` directly
- `RELEASE.md`: step-by-step maintainer release checklist
- Release workflow now renames binaries to platform-specific asset names (`llm-manager-linux-x86_64`, `llm-manager-macos-arm64`, `llm-manager-windows-x86_64.exe`) and publishes `SHA256SUMS`

### Changed
- Release workflow artifacts renamed so the auto-updater can find them by platform name

---

## [0.14.0] — 2026-05-30

### Added
- System tray icon on Windows and macOS (`tray-icon 0.24`): green/grey status circle, context menu (Show Window / Start / Stop / Restart / Quit)
- Close-to-tray: X button hides the window; Quit menu item exits; only active when a tray icon is present
- Launch at login: XDG autostart on Linux, LaunchAgent on macOS, `Run` registry key on Windows; toggle in Settings → Advanced
- `start_minimized: bool` in `AppConfig`: hides window at launch when proxy is already running
- `launch_at_login: bool` in `AppConfig`: reflects actual OS state on startup (one-time sync)
- `process::is_running()` convenience function

### Changed
- Settings → Advanced: was a stub; now contains OS Integration (launch at login, start minimized) and Diagnostics sections

---

## [0.13.0] — 2026-05-30

### Added
- One-click llama-server install: `do_install_llama_server()` fetches the latest `ggml-org/llama.cpp` release for the current platform (win-avx2-x64, macos-arm64, ubuntu-x64, ubuntu-arm64)
- `install_llama_server_logged()` in `setup.rs`: downloads ZIP/tar.gz, extracts `llama-server[.exe]`, streams progress to the console
- `llama_server_port: Option<u16>` on `ModelConfig` (default None, backward-compatible)
- `allocate_llama_ports(cfg)`: assigns TCP ports from 8080 sequentially on proxy start
- `start_llama_servers()`: spawns a `llama-server` process per LlamaCpp model; polls `/health` for up to 30 s before starting LiteLLM
- `stop_llama_servers()`: sends SIGTERM/taskkill to all tracked PIDs on proxy stop
- `llama_pids: HashMap<String, u32>` and `llama_installing: bool` in `GuiState`
- "Install" button for the llama-server row in Settings → Components
- Amber warning in LlamaCpp model cards when llama-server is not installed
- `process::kill_by_pid(pid)`: public wrapper around the existing platform kill logic

---

## [0.12.0] — 2026-05-30

### Added
- Model alias routing: `aliases: Vec<String>` on `ModelConfig` — each alias generates an extra LiteLLM `model_list` entry
- Variant tags: `variant_tags: Vec<String>` on `ModelConfig` — each tag creates a concrete LiteLLM entry for size-switch clients
- Local model index cache: `list_popular_families_at()` stores `model_index.json` (24 h TTL) for offline popular panel
- VRAM pressure banner in the models panel: amber warning when configured Ollama model VRAM sum exceeds GPU total
- Automatic VRAM eviction before each pull: sends `keep_alive=0` to the LRU loaded model if the GPU is full

### Changed
- Ollama popular model listing now uses the `/api/tags` and `/api/search` JSON APIs (HTML scraping fully removed)

---

## [0.11.0] — 2026-05-30

### Added
- MCP server health polling every poll cycle: `check_http_health()` and `check_stdio_health()` in `mcp.rs`
- Health LEDs on each MCP server row: green / yellow (unreachable) / red (missing binary) / grey (unknown)
- MCP auto-discovery: `discover_mcp_servers()` scans platform config/data dirs for `manifest.json`; one-click Register button
- `start_mcp_discovery()` background thread runs once at startup

---

## [0.10.0] — 2026-05-30

### Added
- Multi-shard GGUF download: `HfFileSplit` + `group_split_shards()` in `ollama.rs`
- Split-group pills in the HF browser: `"{quant} ×{shard_count}"` format; GPU filter on total size
- `start_split_pull_thread()`: sequential shard download with `.manifest.json` resume
- Resume on re-open: `resume_incomplete_split_downloads()` in `start_startup_checks()`
- `model_path: Option<PathBuf>` on `ModelConfig` for llama.cpp backend entries
- `do_start_split_download()`: auto-creates a LlamaCpp `ModelConfig` on download initiation
- `check_llama_server_component()` in `setup.rs`; llama-server row in Settings → Components

---

## [0.9.0] — 2025

### Added
- GUI module split: monolithic `src/gui.rs` → 9-file `src/gui/` module tree
- Multi-backend routing: `BackendType` enum (`Ollama`, `LlamaCpp`, `OpenAiCompat`, `VLlm`)
- Per-model `ollama_base` URL: supports multiple remote Ollama instances
- llama.cpp, vLLM, LM Studio, and generic OpenAI-compatible backends
- LM Studio model discovery: `~/.lmstudio/models` scan with one-click Import
- Backend health indicators per non-Ollama server URL
- Hot model-size switching via LiteLLM `/model/update` API (no proxy restart)

---

## [0.8.0] — 2025

### Added
- Embedded console: `ConsolePane` with 500-line ring buffer, auto-scroll, smart-scroll unread badge
- Stdin input bar: inline process stdin responder (no modal dialogs)
- All subprocesses use `Stdio::piped()`; no external terminal opens on any platform
- Menu bar with `File → Settings…`
- Settings window: Components, Server, Advanced tabs
- Component status grid with per-component Reinstall and Check All
- Repair banner: amber notification for missing components with one-click Repair Now
- `component_status()` runs in the background at every launch
- App-level rolling file log via `tracing` + `tracing-appender`
- Cross-platform CPU bar via `sysinfo`

### Changed
- Setup section LED grid replaced with console-streamed output and repair banner
- `#![cfg_attr(windows, windows_subsystem = "windows")]` suppresses the Windows console host

---

## [0.7.0] — 2025

### Added
- Linux `.deb` package (`cargo-deb`)
- Linux `.rpm` package (`cargo-generate-rpm`)
- Windows `.msi` installer (WiX v3 `wix/main.wxs`)
- macOS app bundle metadata for `cargo-bundle`
- GitHub Actions release workflow: triggered on `v*` tags; builds all three platforms; publishes to GitHub Release
- Windows added to CI matrix (`windows-latest`)
- `assets/llm-manager.desktop` for Linux desktop integration

---

## [0.6.0] — 2025

### Added
- LiteLLM admin UI health indicator (LED next to "Open UI" button)
- "Open Admin UI" button: starts proxy if stopped, waits for health, opens `/ui`
- `DATABASE_URL` config field forwarded to LiteLLM `general_settings`
- "Use local SQLite" quick-fill button
- One-click embedded PostgreSQL setup flow

---

## [0.5.0] — 2025

### Added
- Live log pane tailing `litellm.log` with level and keyword filters
- Per-model request stats in SQLite: request count, tokens in/out, p50/p95 latency
- Latency sparklines in model cards
- Dismissable Ollama error banner (CUDA init, OOM, version mismatch)
- Bulk download queue with sequential pull threads and Cancel/Dequeue buttons

---

## [0.4.0] — 2025

### Added
- Disk usage per model from `/api/tags` `size` field
- Total disk usage in footer
- Model update detection via manifest digest comparison (`Docker-Content-Digest`)
- "↑ Update" badge and button on stale model cards
- Download cancel via `Arc<AtomicBool>` flag polled between chunks

---

## [0.3.0] — 2025

### Added
- Random 48-char hex API key generated on first run; backfilled in existing configs
- API key display in GUI (masked by default) with reveal, copy, and regenerate buttons
- LiteLLM `master_key` now uses the configured key (removed hardcoded `sk-local`)

### Security
- Removed hardcoded `sk-local` default credential

---

## [0.2.0] — 2025

### Added
- 46-test suite covering config, GPU, Ollama API, process, and health
- GitHub Actions CI: `cargo test` + `cargo clippy -- -D warnings` + release build on Linux and macOS
- `mockito` and `tempfile` dev dependencies

---

## [0.1.0] — 2025

Initial release: native egui desktop app managing a local LiteLLM proxy with bundled uv + Python environment. Supports Ollama model download, GPU VRAM estimation, proxy lifecycle (start/stop/restart), API key configuration, and MCP server registration via CLI and GUI.
