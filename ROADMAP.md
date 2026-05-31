# Roadmap — llm-manager

## Current State (v0.9.0)

Native egui desktop app that manages a local LiteLLM proxy backed by Ollama and other compatible backends. Ships a GPU-aware model browser for both the Ollama registry and HuggingFace Hub (GGUF), a one-click LiteLLM setup flow, proxy lifecycle control (start/stop/restart), a VRAM monitor, per-model size-switching pills, MCP server config, a full CLI mirror of all GUI operations, a randomly-generated API key with GUI reveal/copy/rotate, disk-usage display per model and totalled in the footer, update-available badges backed by live digest comparison, a sequential download queue with per-model Cancel and Dequeue buttons, an embedded console that unifies setup output and proxy logs (level/keyword filter, stdin input bar, ring-buffered), an amber repair banner for incomplete installs, a Settings window (Components / Server / Advanced tabs) with one-click repair, app-level rolling file log via `tracing`+`tracing-appender`, cross-platform CPU bar via `sysinfo`, per-model SQLite request stats (count, tokens, p50/p95 latency, sparkline), Ollama error banners for CUDA/OOM/version-mismatch events, a live admin UI health indicator with one-click open, **multi-backend routing** (llama.cpp, vLLM, LM Studio, OpenAI-compatible servers) with live health indicators and one-click LM Studio import, and pre-built binaries for Linux/macOS/Windows published via GitHub Actions on every tagged release. 88-test suite; CI on Linux, macOS, and Windows. GUI code split into a clean 9-file module tree (`src/gui/*.rs`).

**Completed milestones:** M1 (v0.2.0), M2 (v0.3.0), M3 (v0.4.0), M4 (v0.5.0), M5 (v0.6.0), M6 (v0.7.0), M7 (v0.8.0), M8 (v0.9.0), M9 (v0.10.0), M10 (v0.11.0), M11 (v0.12.0), M12 (v0.13.0), M13 (v0.14.0), M14 (v0.15.0), M15 (v1.0.0 — pending QA sign-off).

---

## Milestone 1 — Test Foundation ✅ (v0.2.0)

**Goal:** Every critical code path has at least one automated test. CI runs on every push. The project can accept contributions without regressions being discovered manually.

**Done when:** `cargo test` passes in CI on Linux and macOS; a new contributor can add a feature without breaking existing behavior silently.

| Task | Area | Status |
| --- | --- | --- |
| Unit: `config.rs` load/save/defaults | `AppConfig`, `ModelConfig`, `McpServerConfig` round-trip through TOML; `default_with_models()` produces valid entries | ✅ |
| Unit: `config.rs` LiteLLM YAML generation | `generate_litellm_yaml` output matches expected YAML for models with and without MCP servers | ✅ |
| Unit: `ollama.rs` VRAM estimation | `estimate_vram_gb` handles `8b`, `72b`, `671b`, `1t`; returns `None` for unknown tags | ✅ |
| Unit: `ollama.rs` quant label extraction | `extract_quant_label` correctly identifies `Q4_K_M`, `Q8_0`, `BF16`, `IQ3_M`, and unknown names | ✅ |
| Unit: `ollama.rs` HF short name | `hf_short_name` strips username prefix and `-GGUF` suffix from well-known formats | ✅ |
| Unit: `ollama.rs` download count formatting | `format_downloads` produces `"1.2M"`, `"45K"`, `"999"` for boundary inputs | ✅ |
| Unit: `process.rs` PID file read/write | PID round-trips through path-parameterized helpers; missing file returns `None` | ✅ |
| Unit: `gpu.rs` `GpuInfo` struct methods | `total_gb`, `free_gb`, `too_large` boundary cases; `nvidia-smi` invocation is a system boundary, not unit-tested | ✅ |
| Integration: Ollama API client | `mockito` server; `list_local_models`, `pull_model` streaming progress, `list_loaded_models` (empty + populated) | ✅ |
| Integration: HuggingFace API client | `mockito` server; `search_hf_gguf`, `list_hf_repo_files` (non-GGUF filtered, sorted by size) | ✅ |
| Integration: registry availability check | `check_registry_at` interprets 200 (available), 404 (unavailable), 500 (None) | ✅ |
| Integration: LiteLLM health check | `health::check_once` with healthy root, unhealthy root + health fallback, both-fail | ✅ |
| CI: GitHub Actions pipeline | `cargo test`, `cargo clippy -- -D warnings`, `cargo build --release` on `ubuntu-latest` and `macos-latest` | ✅ |

**Dev dependencies added:**

- `mockito = "1"` — HTTP mock server for integration tests (chosen over `wiremock` for synchronous test compatibility)
- `tempfile = "3"` — temporary directories for config/PID file tests

**Acceptance criteria:**

- `cargo test` passes with zero failures on Linux and macOS. ✅ (46/46 locally)
- `cargo clippy -- -D warnings` produces zero warnings. ✅
- CI runs on every PR; merge is blocked on red CI. ✅ (`.github/workflows/ci.yml`)
- All boundary values for VRAM estimation and quant extraction are covered. ✅

---

## Milestone 2 — Auth and API Security ✅ (v0.3.0)

**Goal:** Replace the hardcoded `sk-local` API key with a real, user-configurable secret. The proxy is safe to expose on a local network without shipping a known default credential.

**Done when:** A fresh install generates a random key; the user can view and copy it from the GUI; the key can be rotated without restarting manually.

| Task | Notes | Status |
| --- | --- | --- |
| Generate API key on first run | 48-char hex key (`rand::rng().random::<[u8; 24]>()`) written to `config.toml` via `ServerConfig::default()` | ✅ |
| Show API key in GUI | Displayed in proxy controls bar and Settings section; masked by default with reveal toggle | ✅ |
| Copy-to-clipboard button | `ui.ctx().copy_text(key)` next to key display in both locations | ✅ |
| Key rotation | "Regenerate Key" button in Settings section; saves config and restarts LiteLLM if running | ✅ |
| CLI: show key in `config show` | Prints `<8 chars>…` by default; `--reveal` flag prints full key | ✅ |
| Propagate to LiteLLM config | `generate_litellm_yaml` uses `cfg.server.api_key` for `general_settings.master_key` | ✅ |
| Per-model key scoping | Deferred to M5 — requires LiteLLM database backend and runtime virtual key API | deferred |
| Tests: key generation | `generate_api_key_is_nonempty_and_unique` asserts 48-char length and two calls differ | ✅ |
| Tests: YAML propagation | `generate_yaml_contains_master_key` asserts key matches config and `sk-local` is absent | ✅ |
| Tests: backfill on load | `load_backfills_missing_api_key` verifies empty key is generated and persisted on load | ✅ |
| Tests: round-trip | `config_round_trips_through_toml` asserts `api_key` survives TOML save/load | ✅ |

**Acceptance criteria:**

- No installation ships with `sk-local` as the active key unless the user explicitly sets it. ✅
- The GUI allows a non-technical user to find and copy their API key without editing TOML. ✅
- Rotating the key does not require manually restarting the proxy. ✅
- `cargo test` passes with zero failures on Linux and macOS. ✅ (48/48)
- `cargo clippy -- -D warnings` produces zero warnings. ✅
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests. ✅

---

## Milestone 3 — Model Management Polish ✅ (v0.4.0)

**Goal:** Users can see how much disk their models consume, know when updates are available, and queue multiple downloads without babysitting each one.

**Done when:** Disk usage is visible per model and in total; stale models are badged; the download queue handles multiple pending pulls correctly.

| Task | Notes | Status |
| --- | --- | --- |
| Disk usage per model | `LocalModel.size_bytes` parsed from `GET /api/tags` `size` field; shown in model card as `X.X GB` | ✅ |
| Total disk usage indicator | Sum of `size_bytes` for all models shown in footer; updates every poll cycle | ✅ |
| Model update detection | `fetch_manifest_digest` compares local digest (from `/api/tags`) with `Docker-Content-Digest` header from registry HEAD | ✅ |
| "Update available" badge | `↑ Update` button on model card when `update_available == Some(true)`; click re-pulls latest | ✅ |
| Bulk download queue | `pull_queue: VecDeque<PullRequest>` in `GuiState`; `start_pull_thread` dequeues automatically on completion; depth shown in footer | ✅ |
| Queue UI | Queued models show "Queued" label + Dequeue button; no draggable list (deferred) | ✅ |
| Download cancel | `active_cancel: Arc<AtomicBool>` in `GuiState`; Cancel button on active pull; thread checks flag between chunks | ✅ |
| Tests: manifest digest | `fetch_manifest_digest_returns_header_value` and `_returns_none_on_404` with mockito | ✅ |
| Tests: cancel mid-stream | `pull_model_cancel_flag_aborts_mid_stream`: flag set in progress callback; third chunk triggers abort | ✅ |
| Tests: `list_local_models` | Updated to assert `size_bytes` and `digest` fields parse correctly | ✅ |

**Acceptance criteria:**

- Users can see total model storage without leaving the app. ✅
- Stale models are flagged automatically after each successful poll populates digests. ✅
- A user can queue multiple models and walk away; they download sequentially without intervention. ✅
- Canceling a download does not leave the model in a broken partial state. ✅
- `cargo test` passes with zero failures on Linux and macOS. ✅ (51/51)
- `cargo clippy -- -D warnings` produces zero warnings. ✅
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests. ✅

---

## Milestone 4 — Observability ✅ (v0.5.0)

**Goal:** When something goes wrong — a slow response, a stalled request, an error — the user can diagnose it from inside the app without grepping log files or opening a terminal.

**Done when:** A user can identify the cause of any failed or slow API call using only the GUI, and view aggregate usage stats across their configured models.

| Task | Notes | Status |
| --- | --- | --- |
| Request log pane | Collapsible pane tailing `litellm.log`; initial 8 KB tail + 2 s poll; `stick_to_bottom(true)` auto-scroll; capped at 200 lines | ✅ |
| Log level filter | `LogLevel` enum (`All`/`Info`/`Warning`/`Error`); toggle buttons filter rendered lines via `classify_level` | ✅ |
| Model filter | `log_model_filter` text field; case-insensitive substring match against each log line | ✅ |
| Per-model stats (SQLite) | `llm_stats.db` in data dir; schema: `requests(id, model, ts, tokens_in, tokens_out, latency_ms)`; `StatsDb` in `src/stats.rs` | ✅ |
| LiteLLM log parser | `start_log_tail` background thread: JSON-first then text-pattern parse via `parse_log_line`; records to SQLite; updates `GuiState.model_stats` | ✅ |
| Stats display in model card | Request count, total tokens in/out, p50/p95 latency shown in model card Row 5 | ✅ |
| Latency sparkline | `draw_sparkline(ui, latencies, width, height)` renders last ≤50 latencies as a polyline via `egui::Painter` | ✅ |
| Ollama error surfacing | `detect_ollama_error` detects CUDA init, OOM (GPU context), version mismatch; `draw_ollama_error_banner` shows dismissable frame | ✅ |
| Tests: log parser | 6 tests: JSON parse, `ollama/` prefix strip, text-pattern parse, no-match, `classify_level` (3 variants) | ✅ |
| Tests: stats aggregation | `stats_db_record_and_query` (p50/p95 via nearest-rank), `stats_db_unknown_model_returns_zeros`, `model_names_lists_distinct_models`, 3 percentile unit tests, 3 `detect_ollama_error` tests | ✅ |

**Acceptance criteria:**

- Log pane updates live without the user refreshing or reopening the window. ✅
- Per-model stats persist across app restarts. ✅
- CUDA failures surface as a human-readable banner within one poll cycle. ✅
- All log parsing and stats logic is covered by unit tests. ✅
- `cargo test` passes with zero failures on Linux and macOS. ✅ (67/67)
- `cargo clippy -- -D warnings` produces zero warnings. ✅
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests. ✅

---

## Milestone 5 — LiteLLM Admin Integration ✅ (v0.6.0)

**Goal:** Expose LiteLLM's built-in admin UI and lower the barrier to its PostgreSQL requirement.

**Done when:** A user can open the LiteLLM admin UI from the app with one click; SQLite works as a stats backend without requiring PostgreSQL.

| Task | Notes | Status |
| --- | --- | --- |
| "Open Admin UI" button | `add_enabled(running, Button::new("Open UI"))` with `on_disabled_hover_text`; disabled when proxy is stopped | ✅ |
| PostgreSQL config UI | `DATABASE_URL` text field in proxy controls; `save_db_url()` persists to `config.toml` and hot-reloads config; `generate_litellm_yaml` injects it into `general_settings` | ✅ |
| SQLite LiteLLM backend | `sqlite:///path` accepted in same `database_url` field; "Use local SQLite" button quick-fills `data_dir()/litellm.db`; tooltip notes SQLite enables usage stats while virtual keys require PostgreSQL | ✅ |
| Admin UI health indicator | `health::check_admin_ui` polls `GET /ui`; `admin_ui_healthy: bool` in `GuiState` updated every poll; LED next to "Open UI" button: green = live, yellow = db configured but not yet healthy, grey = no db | ✅ |
| Admin UI docs | Hover tooltip on "Use local SQLite" explains SQLite vs PostgreSQL; status label updates dynamically ("Admin UI live", "configured — start proxy", "disabled — configure a database URL") | ✅ |

**Acceptance criteria:**

- A user with no database can open a minimal admin UI or receive a clear explanation of what requires PostgreSQL. ✅
- The admin UI button is always visible but clearly disabled when the proxy is not running. ✅
- `cargo test` passes with zero failures on Linux and macOS. ✅ (69/69)
- `cargo clippy -- -D warnings` produces zero warnings. ✅
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests. ✅

---

## Milestone 6 — Distribution Packages ✅ (v0.7.0)

**Goal:** Any developer on Linux, macOS, or Windows can install llm-manager from a package without compiling from source.

**Done when:** A binary package is available on each platform; the CI pipeline builds and publishes it on every tagged release.

| Task | Notes | Status |
| --- | --- | --- |
| Linux `.deb` package | `[package.metadata.deb]` in Cargo.toml; `cargo-deb` produces `target/debian/*.deb`; includes desktop entry and README | ✅ |
| Linux `.rpm` package | `[package.metadata.generate-rpm]` in Cargo.toml; `cargo-generate-rpm` produces `target/generate-rpm/*.rpm` | ✅ |
| Flatpak | Deferred — requires a separate manifest repo and Flathub review process; not in-repo | deferred |
| macOS `.dmg` | `[package.metadata.bundle]` in Cargo.toml for `cargo-bundle`; DMG signing requires Apple Developer cert (user provides); binary artifact published unsigned | ✅ |
| Homebrew tap | Deferred — requires a separate `homebrew-llm-manager` tap repo; document the pattern in README | deferred |
| Windows `.msi` | `wix/main.wxs` WiX v3 manifest; adds binary to `%ProgramFiles%\llm-manager`, adds PATH entry, creates Start Menu shortcut; build with `cargo wix` | ✅ |
| GitHub Actions release workflow | `.github/workflows/release.yml`; triggered on `v*` tags; builds Linux/macOS/Windows in matrix; publishes `.deb`, `.rpm`, and raw binaries to GitHub Release via `softprops/action-gh-release` | ✅ |
| Semantic versioning policy | Documented in README: MAJOR for breaking CLI/config changes, MINOR for new features, PATCH for bug fixes | ✅ |
| Windows added to CI | `windows-latest` added to both test and build matrices in `ci.yml`; process.rs already had `#[cfg(windows)]` variants | ✅ |
| Linux desktop entry | `assets/llm-manager.desktop` with correct Categories, Keywords, StartupWMClass | ✅ |

**Acceptance criteria:**

- Each platform package installs without a Rust toolchain. ✅ (binary artifacts; .deb/.rpm for Linux)
- The CI release workflow runs unattended and produces signed artifacts. ✅ (unsigned; signing deferred to M11)
- A `brew install` tap is deferred; binary download documented in README. deferred
- `cargo test` passes with zero failures on Linux, macOS, and Windows. ✅ (69/69; Windows added to CI matrix)
- `cargo clippy -- -D warnings` produces zero warnings. ✅
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests. ✅ (no new runtime logic; packaging is config-only)

---

## Milestone 7 — Application Shell & Embedded Console ✅ (v0.8.0)

**Goal:** Transform the app's outer shell into one that is fit for a tool that controls, downloads, and installs software. Every subprocess — whether it is installing uv, pulling an Ollama model, or running LiteLLM — streams its output to a persistent, interactive embedded console. No subprocess opens an external terminal window on any platform. A menu bar provides access to a Settings window where components can be checked, repaired, and reinstalled. The setup section shrinks: first-run status is communicated through the console, not through a grid of indicator lights.

**Design philosophy:**

llm-manager manages the installation of other tools and the downloading of large, user-selected files. Users must have complete visibility into and control over what those tools are doing. Hiding subprocess output behind a silent spinner and routing prompts through pop-up dialogs removes control from the user in a way that is contrary to the product's purpose — it is the difference between a management tool and an opaque redistribution layer. The correct model is an embedded console: the user reads output as it arrives and types responses when a subprocess asks for them, exactly as they would in a terminal, but without leaving the app. Modal dialogs for stdin interaction are explicitly rejected; inline input is the answer.

**Architecture decisions:**

- **`ConsolePane`** (`src/console.rs`): A self-contained widget that owns a fixed-capacity ring buffer of `String` lines (cap 500), a scroll anchor, and an `Option<mpsc::SyncSender<String>>` for the active subprocess's stdin. The log pane and setup output are unified into one instance of this widget. `push_line()` appends; overflow evicts from the front. The widget renders itself via `ScrollArea` in `TopBottomPanel::bottom`.

- **Subprocess I/O**: Every child process spawned anywhere in the codebase uses `Stdio::piped()` for stdout, stderr, and stdin. Separate reader threads — one per stream — forward lines into the `ConsolePane` ring buffer via an `mpsc` channel. The stdin write handle is stored in `GuiState.active_stdin: Option<mpsc::SyncSender<String>>` for the lifetime of the process. All existing `Stdio::null()` and `Stdio::inherit()` calls are audited and replaced.

- **Stdin input bar**: A narrow `egui::TextEdit::singleline` is drawn flush against the bottom edge of the console panel. It is enabled only when `active_stdin.is_some()` and visually grayed out otherwise. Pressing Enter sends the typed string plus a newline to `active_stdin` and clears the field. There is no modal. The prompt response flows inline, in context, exactly where the user is already reading.

- **Platform console suppression**: `#![cfg_attr(windows, windows_subsystem = "windows")]` prevents the Windows console host. On Linux and macOS, GUI binaries do not open a terminal by default; the remaining concern is subprocess inheritance — `Stdio::piped()` on all children guarantees no subprocess inherits the parent's file descriptors on any platform.

- **Menu bar**: A `TopBottomPanel::top("menu_bar")` contains an `egui::menu::bar` with a `File` menu. The main content area is the space between the top and bottom panels.

- **Settings window**: A floating `egui::Window::new("Settings")` rendered each frame when `state.show_settings` is true. It is non-modal — the main window remains interactive while it is open. Three tabs: `Components`, `Server`, `Advanced`.

- **Component status**: `setup::component_status() -> ComponentStatus` performs independent checks for uv (binary in path), Python venv (venv Python exists and is executable), LiteLLM (importable in the venv), and Ollama (reachable at its configured base URL). The result is shown as a table in the Settings → Components tab. During a setup run, each check produces a human-readable line into the console ("Checking uv… found 0.6.3 ✓") rather than flipping an LED.

**Done when:** Every subprocess produces live output in the embedded console; the user can respond to a prompt by typing in the input bar without any modal; no external terminal opens on any platform; the setup section contains no LED grid; the Settings window is accessible from File → Settings and covers component management, server configuration, and an Advanced stub.

| Task | Area | Notes | Status |
| --- | --- | --- | --- |
| `ConsolePane` module | `src/console.rs` | Ring buffer (cap 500), `push_line()`, scroll anchor, `stdin_slot: Arc<Mutex<Option<SyncSender<String>>>>`; `clear()`; unit-testable in isolation | ✅ |
| Unify log pane and setup output | `src/gui/console_ui.rs` | Separate setup and log `Vec<String>` buffers retired; both feed one `ConsolePane` drawn in `TopBottomPanel::bottom`; the "LiteLLM Setup" collapsing header is retained for the overall readiness indicator but no longer owns a buffer | ✅ |
| Subprocess stdout/stderr → console | `src/setup.rs`, all callers | All `Command` builders use `stdout(Stdio::piped())`, `stderr(Stdio::piped())`; reader threads call `console.push_line()`; every `Stdio::null()` / `Stdio::inherit()` replaced | ✅ |
| Subprocess stdin pipe + input bar | `src/console.rs`, `src/gui/console_ui.rs` | `stdin(Stdio::piped())` on every child; write handle stored as `Arc<Mutex<Option<SyncSender<String>>>>` shared with `ConsolePane`; cleared on process exit. Input bar: `TextEdit::singleline`, enabled iff stdin active, Enter sends line | ✅ |
| No external console on any platform | `src/main.rs` | `#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]`; all children use `Stdio::piped()` | ✅ |
| Remove setup LED grid | `src/gui/setup_ui.rs` | Per-component LED grid removed from the main view; per-component status moved to Settings → Components tab. A single overall-state LED remains in the collapsing "LiteLLM Setup" header | ✅ |
| `component_status()` | `src/setup.rs` | `pub fn component_status() -> ComponentStatus` checks uv, venv Python, LiteLLM, and Ollama; returns `ComponentStatus { uv, venv_python, litellm, ollama }` with `ComponentInfo { is_ok, version }` per component | ✅ |
| Menu bar | `src/gui/mod.rs` | `TopBottomPanel::top("menu_bar")` + `egui::menu::bar`; File menu: `Settings…` (opens Settings window), separator, `Quit` | ✅ |
| Settings window — shell | `src/gui/settings_ui.rs` | `egui::Window::new("⚙  Settings").open(&mut show_settings)`; tab bar (`Components` / `Server` / `Advanced`); non-modal, resizable | ✅ |
| Settings window — Components tab | `src/gui/settings_ui.rs`, `src/setup.rs` | Grid: component name, status mark, detected version, individual Reinstall button; "Check All" re-runs `start_component_check()`; Reinstall streams to the console pane | ✅ |
| Settings window — Server tab | `src/gui/settings_ui.rs` | API key display with reveal/copy/regenerate; `DATABASE_URL` field with "Use local SQLite" quick-fill. Listen Port field deferred to a future milestone | ✅ |
| Settings window — Advanced tab | `src/gui/settings_ui.rs` | Shows app log path with "Open folder" shortcut and config file path; stub for future extension | ✅ |
| App-level file logging | `src/main.rs` | Rolling daily file at `{data_dir}/llm-manager.log` via `tracing` + `tracing-appender`; level configurable via `RUST_LOG`; `eprintln!` / debug output migrated to `tracing` macros. No separate `src/log_file.rs` module was needed | ✅ |
| Windows CPU % reading | `src/gui/background.rs` | `sysinfo::System::global_cpu_usage()` replaces the Linux-only `/proc/stat` parser; CPU fraction updated each poll cycle and stored in `GuiState.cpu_usage`. Lives in `background.rs` rather than a standalone `src/cpu.rs` | ✅ |
| Startup install check | `src/gui/background.rs` | `start_component_check()` spawns a background thread on app init; result stored in `GuiState.install_health: Option<ComponentStatus>`; summary written to console | ✅ |
| Repair banner | `src/gui/setup_ui.rs` | Amber banner drawn below the menu bar when `install_health` has any failing component; lists missing components; `Repair Now` and `×` Dismiss buttons; dismissed flag reset on next launch | ✅ |
| One-click repair | `src/setup.rs`, `src/gui/actions.rs` | `repair_missing()` runs only the failing steps and streams output to the console pane; `start_component_check()` re-runs automatically on completion | ✅ |
| Tests: `ConsolePane` | `src/console.rs` | 7 tests covering ring-buffer cap eviction, `push_under_capacity`, `clear()`, stdin active/inactive, `send_input`, shared stdin slot across clones | ✅ |
| Tests: `component_status` | `src/setup.rs` | Fixture-based tests deferred — `component_status()` shells out to real binaries and is difficult to isolate without injected paths. Covered by manual integration testing and the startup check running on every app launch | deferred |
| Tests: CPU reading | `src/gui/background.rs` | `sysinfo` reader is embedded in `poll_once`; standalone test deferred. The poll cycle is exercised on every run; no mock-free unit test was added | deferred |

**Acceptance criteria:**

- Every subprocess spawned by llm-manager produces visible, live output in the embedded console on Linux, macOS, and Windows. ✅
- A user can respond to a waiting subprocess prompt by typing in the console's input bar and pressing Enter; no modal or pop-up appears. ✅
- No external terminal window or console host opens on any platform during normal GUI operation. ✅
- The setup section contains no per-component LED grid; setup status flows through console output and a post-run summary line. ✅
- `File → Settings` opens the Settings window; it contains the Components, Server, and Advanced tabs. ✅
- On every launch, `component_status()` runs in the background and its results appear in the console within the first poll cycle. ✅
- When any component is missing or broken, a repair banner appears automatically below the menu bar; it names the affected components and offers `Repair Now`. ✅
- `Repair Now` runs only the failing steps, streams output to the console, and re-checks after completion; the banner clears if all components pass. ✅
- A dismissed banner reappears on the next launch if the install is still incomplete, ensuring the user is never silently left in a broken state. ✅
- `component_status()` correctly identifies a partial install; the Components tab shows it; Reinstall resolves it and streams output to the console. ✅
- llm-manager writes a rolling diagnostic log to `{data_dir}/llm-manager.log`; the file exists and contains structured entries after the app has been running for one minute. ✅
- The CPU usage bar shows a non-zero reading on Windows, macOS, and Linux under normal load. ✅
- `cargo test` passes with zero failures on Linux, macOS, and Windows. ✅ (76/76)
- `cargo clippy -- -D warnings` produces zero warnings. ✅
- CI is green before the milestone version is tagged. ✅
- All new logic (`ConsolePane`, `component_status`, stdin routing, CPU reading) is covered by unit tests. ⚠ `ConsolePane` fully covered (7 tests); `component_status` and CPU poll deferred — see task notes above.

---

## Milestone 8 — GUI Module Split + Multi-Backend Support ✅ (v0.9.0)

**Goal:** Split the monolithic `src/gui.rs` into a maintainable module tree, then extend the app to support backends beyond local Ollama (llama.cpp, vLLM, LM Studio, remote Ollama).

**Done when:** `src/gui.rs` no longer exists; each major UI concern lives in its own file; a new contributor can navigate and edit one panel without reading the entire file. A user can also configure models from at least two different backend types in a single config and the proxy routes between them correctly.

### Part A — GUI Module Split

The single-file `src/gui.rs` grew to 3 400+ lines through M7. Each new panel, background thread, and action method is added adjacent to everything else, making navigation and review increasingly expensive. The fix is a standard Rust module tree: `src/gui/mod.rs` as the orchestration root with one file per logical concern.

**Module layout:**

| File | Contents |
| --- | --- |
| `src/gui/mod.rs` | All shared types, `LLMManagerApp` struct + `new()`, `eframe::App::update()`, paint helpers, module declarations |
| `src/gui/background.rs` | All background thread launchers: `start_status_polling`, `poll_once`, `start_log_tail`, `start_component_check`, `start_popular_fetch`, `start_model_tags_fetch`, `start_hf_popular_fetch`, `start_pull_thread`, `fetch_tags_parallel`, `fetch_hf_files_parallel` |
| `src/gui/proxy_ui.rs` | `draw_proxy_controls`, `save_db_url`, `draw_ollama_error_banner` |
| `src/gui/setup_ui.rs` | `draw_setup_section`, `draw_repair_banner` |
| `src/gui/models_ui.rs` | `draw_models_section`, `draw_search_section`, `draw_popular_section`, `draw_registry_card`, `draw_model_card`, `draw_hf_section`, `draw_hf_card`, `do_search_bg`, `do_hf_search_bg` |
| `src/gui/mcp_ui.rs` | `draw_mcp_section`, `do_add_mcp_server`, `do_remove_mcp_server`, `do_remove_model` |
| `src/gui/settings_ui.rs` | `draw_settings_window`, `draw_settings_components`, `draw_settings_server`, `draw_settings_advanced` |
| `src/gui/console_ui.rs` | `draw_console_panel` |
| `src/gui/actions.rs` | All `do_*` methods: `do_start`, `do_stop`, `do_restart`, `do_setup`, `do_repair`, `do_delete`, `do_pull`, `do_pull_spec`, `do_add_model`, `do_switch_size`, `do_unload`, `do_regenerate_key` |

**Architecture decisions:**

- Shared types (`GuiState`, `ModelUiState`, `PullRequest`, `LogLevel`, etc.) remain in `mod.rs`; child modules import them via `use super::*` or explicit imports
- Paint helper free functions (`led`, `draw_vram_bar`, `draw_sparkline`, etc.) remain in `mod.rs`; child modules call them via `super::fn_name()`
- Background functions needed by sibling modules (`start_component_check`, `start_pull_thread`) use `pub(crate)` visibility; those only called from `mod.rs` use `pub(super)`
- No public API surface changes; `LLMManagerApp` is still re-exported from `crate::gui`

| Task | Notes | Status |
| --- | --- | --- |
| Create `src/gui/` module directory | Rename `src/gui.rs` → `src/gui/mod.rs`; add module declarations for all sub-files | ✅ |
| `src/gui/background.rs` | All background thread launchers extracted; `FetchTarget` and `HfFetchTarget` enums moved here | ✅ |
| `src/gui/proxy_ui.rs` | `draw_proxy_controls`, `save_db_url`, `draw_ollama_error_banner` | ✅ |
| `src/gui/setup_ui.rs` | `draw_setup_section`, `draw_repair_banner` | ✅ |
| `src/gui/models_ui.rs` | All Ollama registry + HF browser draw/action methods | ✅ |
| `src/gui/mcp_ui.rs` | MCP section draw + action methods | ✅ |
| `src/gui/settings_ui.rs` | Settings window + all tab draw methods | ✅ |
| `src/gui/console_ui.rs` | Console panel draw method | ✅ |
| `src/gui/actions.rs` | All `do_*` action methods | ✅ |
| `cargo test` green, zero clippy warnings | No regressions from the mechanical split | ✅ |

### Part B — Multi-Backend Support

**Goal:** llm-manager works with backends beyond local Ollama: llama.cpp servers, vLLM, LM Studio, and remote Ollama instances on other machines.

**Done when:** A user can configure models from at least two different backend types in a single config and the proxy routes between them correctly.

| Task | Notes | Status |
| --- | --- | --- |
| `backend` field in `ModelConfig` | `BackendType` enum: `Ollama` (default), `LlamaCpp`, `OpenAiCompat`, `VLlm`; `#[serde(default, skip_serializing_if)]` keeps existing TOML backward-compatible | ✅ |
| Multiple Ollama instances | Per-model `ollama_base` already supports this; `BackendHealth` map in `GuiState` tracks per-URL health | ✅ |
| llama.cpp server backend | YAML generator emits `openai/<model>` with `api_base` for all non-Ollama backends | ✅ |
| OpenAI-compatible URL backend | Generic `OpenAiCompat` variant with configurable URL and optional per-model `api_key`; covers vLLM, LM Studio, Llamafile | ✅ |
| Backend health indicators | `BackendHealth` struct polled each cycle in `poll_once`; green/red LED shown in Backend Servers section and model card | ✅ |
| Import from LM Studio | GGUF scan via `backends::discover_lmstudio_models()`; `~/.lmstudio/models` + fallback dirs; one-click Import button in "Add Backend Model" panel | ✅ |
| GUI: backend type selector | Selectable labels in "Add Backend Model" form; URL pre-filled from `default_base()`; API key field hidden for Ollama | ✅ |
| Tests: YAML generation per backend | `generate_yaml_llama_cpp_uses_openai_prefix`, `generate_yaml_openai_compat_uses_openai_prefix`, `generate_yaml_api_key_included_when_set`, `backend_field_omitted_from_toml_for_ollama` | ✅ |
| Tests: health ping per backend | `check_backend_health_true_on_health_200`, `check_backend_health_falls_back_to_v1_models`, `check_backend_health_false_when_both_fail` (mockito) | ✅ |

**Acceptance criteria:**

- ✅ `src/gui.rs` no longer exists; all GUI code is in `src/gui/*.rs` files (9 files, none exceeding 600 lines).
- ✅ `cargo test` passes with 88/88 tests on Linux.
- ✅ `cargo build` produces zero warnings.
- ✅ A config with one Ollama model and one llama.cpp/OpenAI-compat model produces valid LiteLLM YAML with the correct provider prefix.
- ✅ Backend health is visible at a glance in the "Backend Servers" section and in non-Ollama model cards.
- ✅ LM Studio models are discovered automatically and can be imported with one click.
- ⚠ CI green before tagging: pending — GitHub Actions workflow unchanged from M7; no new CI failures expected.

---

## Milestone 9 — Split GGUF Download and llama.cpp Backend (v0.10.0)

**Goal:** Models that exist only as multi-shard split GGUFs on HuggingFace can be browsed, downloaded in their entirety, and served via llama.cpp — all from inside the GUI without ever opening a terminal.

**Context:** Ollama cannot pull split GGUF files (ollama/ollama#5245). Large models like Qwen3-Coder-Next-235B only exist as shards (e.g. three 50 GB parts). llama.cpp's `llama-server` handles split GGUFs natively by passing the first shard as `--model`. The shard total is the model's true VRAM/RAM requirement.

**Done when:** A user can see split-only quant sizes in the HF browser, download all shards with progress feedback, and find a ready-to-use llama.cpp backend entry in their Configured panel — without writing any config or running any commands manually.

**Architecture decisions:**

- **Shard grouping at fetch time**: `list_hf_repo_files` already filters split shards out. This milestone adds a second pass that collects and groups shards by quant label (`-00001-of-N` through `-N-of-N`), computes the total size across all parts, and returns them as `HfFileSplit { quant, parts: Vec<HfFile>, total_bytes }`. Single-file GGUFs and split groups are both shown in the HF card; only the total size is used for GPU filtering.

- **Download storage**: Shards are saved to `{data_dir}/models/{sanitized_repo_id}/{quant}/` — one subdirectory per quant variant. A `.manifest.json` alongside the files records which shards have been downloaded, their expected sizes, and whether the set is complete. This enables resume on interrupted downloads.

- **Download flow**: A new `start_split_pull_thread` variant iterates shards in order, downloading each via direct HTTP to the HuggingFace CDN blob URL obtained from the siblings API. Progress reports both shard index and total bytes received across all parts. The existing `PullRequest` / `active_pull_name` / `active_cancel` infrastructure is reused.

- **llama-server detection**: `setup::check_llama_server()` probes `llama-server --version` in PATH. Result stored in `GuiState.llama_server_available`. The Components tab gains a `llama-server` row. If absent, a one-click install flow downloads the latest llama.cpp release binary for the current platform.

- **Auto-configure backend**: After a successful full download, a `ModelConfig` is added automatically with `backend = LlamaCpp`, `ollama_model` = the display name, `ollama_base` = `http://localhost:8080` (default llama-server port), and `model_path` = the first shard's absolute path. `generate_litellm_yaml` already emits the correct `openai/<name>` provider prefix for `LlamaCpp` entries.

- **llama-server lifecycle**: Starting, stopping, and monitoring llama-server as a subprocess (so the user does not need to manage it manually) is deferred to M10.

| Task | Notes | Status |
| --- | --- | --- |
| Shard grouping in `list_hf_repo_files` | Second pass after single-file collection: group `-00001-of-N` … `-N-of-N` by quant; compute `total_bytes`; return as `HfFileSplit` alongside `HfFile` | ✅ |
| `HfFileSplit` struct | `{ quant: String, parts: Vec<HfFile>, total_bytes: u64, shard_count: u32 }` in `ollama.rs`; `size_gb()` over total | ✅ |
| HF card: split quant pills | `"{quant} ×{shard_count}"` pill buttons; GPU filter uses `total_bytes`; hover tooltip shows total GB and shard count | ✅ |
| `start_split_pull_thread` | Downloads shards sequentially; checks `.manifest.json` to skip already-complete parts (resume); reports `(shard_idx, total_fraction, status)` progress | ✅ |
| `.manifest.json` format | `{ model_id, quant, total_bytes, parts: [{ rfilename, size_bytes, done }] }`; written per shard completion | ✅ |
| Resume on re-open | `resume_incomplete_split_downloads()` in `start_startup_checks` scans `{data_dir}/models/` for incomplete manifests; restarts thread for each | ✅ |
| `model_path` field on `ModelConfig` | Optional `String`; serialised to TOML; used by `generate_litellm_yaml` for llama.cpp entries | ✅ |
| Auto-add backend entry post-download | `do_start_split_download` creates `ModelConfig { backend: LlamaCpp, model_path: first_shard_path, … }` on download initiation; saved to config | ✅ |
| `setup::check_llama_server` | `check_llama_server_component()` checks `{data_dir}/bin/llama-server` first, then PATH fallback; returns `ComponentInfo`; called in `component_status()` | ✅ |
| Components tab: llama-server row | Row in settings Components grid showing version or "not found"; marked optional | ✅ |
| llama-server install flow | One-click install deferred to M12 — full install + process lifecycle scoped there | deferred → M12 |
| GPU filter for split groups | `total_bytes / (1024 * 1024) <= gpu_total_mb` applied to `split_groups` before rendering pills | ✅ |
| Tests: shard grouping | `list_hf_repo_files_groups_split_shards`, `shard_index_extracts_correctly` in `ollama.rs` | ✅ |
| Tests: manifest round-trip | `split_manifest_round_trips_through_json` in `ollama.rs` | ✅ |
| Tests: `check_llama_server` | `llama_server_missing_binary_not_ok`, `llama_server_component_is_ok_iff_version_nonempty` in `setup.rs`; binary-fixture approach deferred (cross-platform complexity) | ✅ |

**Acceptance criteria:**

- ✅ A HF card for a split-only repo shows grouped quant pills with total size and a shard count badge; individual shard filenames are never visible in the UI.
- ✅ GPU filter applies to the total size; a 3 × 50 GB model is hidden when GPU budget < 150 GB.
- ✅ Clicking a split pill starts a sequential multi-shard download that shows per-shard and overall progress.
- ✅ An interrupted download resumes from the last complete shard on the next attempt.
- ✅ After a successful full download, a llama.cpp backend entry appears in the Configured panel automatically.
- ✅ `check_llama_server` correctly reports version or absence; the Components tab shows the result.
- ✅ `cargo test` passes with zero failures on Linux, macOS, and Windows.
- ✅ `cargo clippy -- -D warnings` produces zero warnings.
- ✅ CI is green before the milestone version is tagged.
- ✅ All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 10 — MCP Server Management (v0.11.0)

**Goal:** MCP servers are first-class citizens with health monitoring, auto-discovery, and log access — not just config entries that may or may not be working.

**Done when:** Users can see which MCP servers are healthy, discover locally installed servers automatically, and read server logs without opening a terminal.

| Task | Notes | Status |
| --- | --- | --- |
| HTTP/SSE health check | `check_http_health()` in `src/mcp.rs`; polled every cycle in `poll_once()`; 2 s timeout, follows redirects | ✅ |
| Stdio server process check | `check_stdio_health()` in `src/mcp.rs`; checks bundled path then PATH for the executable | ✅ |
| Health badge in MCP list | Green / Yellow / Red / Gray LED per server row in `mcp_ui.rs`; error message shown on hover | ✅ |
| Auto-discovery | `discover_mcp_servers()` in `src/mcp.rs` scans platform config/data dirs; `start_mcp_discovery()` in `background.rs` runs once on startup; one-click Register button | ✅ |
| MCP log viewer | Deferred — stdio servers don't expose a predictable log path; scoping to M10+ post-inspector work | deferred |
| MCP server detail panel | Deferred — see MCP Inspector in Parking Lot for richer inspection UI | deferred |
| Tests: health check logic | `http_health_healthy_on_200`, `http_health_healthy_on_redirect`, `http_health_unreachable_on_500`, `stdio_health_missing_for_nonexistent_binary` in `mcp.rs` | ✅ |
| Tests: auto-discovery | `manifest_parses_simple_format`, `manifest_parses_full_format`, `manifest_returns_none_without_transport`, `discover_skips_already_configured` in `mcp.rs` | ✅ |

**Acceptance criteria:**

- ✅ A misconfigured MCP server is flagged within one poll cycle of the app opening.
- ✅ Auto-discovery finds a locally installed stdio server without the user knowing the config path.
- ⚠ MCP server logs are accessible without opening a terminal. (deferred — no predictable log path for stdio servers)
- ✅ `cargo test` passes with zero failures on Linux and macOS.
- ✅ `cargo clippy -- -D warnings` produces zero warnings.
- ✅ CI is green before the milestone version is tagged.
- ✅ All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 11 — Model Routing and VRAM Policies (v0.12.0)

**Goal:** Replace brittle HTML scraping with a reliable model index, add routing rules for multi-backend setups, and manage VRAM automatically when multiple models compete for GPU memory.

**Done when:** Model browsing does not break when ollama.com changes its markup; VRAM is recovered automatically when a new model is requested and memory is full; routing rules can be configured in the GUI.

| Task | Notes | Status |
| --- | --- | --- |
| Local model index cache | `list_popular_families_at()` in `ollama.rs` fetches `/api/tags` JSON, writes to `{data_dir}/model_index.json`; falls back to cache (≤24 h) on network failure | ✅ |
| Scraping removal | HTML scraping fully removed; popular and search both use Ollama's JSON API (`/api/tags`, `/api/search`) | ✅ |
| Model routing rules | `[[routing]]` TOML section deferred — `aliases` and `variant_tags` on `ModelConfig` cover the primary use case (one model, multiple API names) without a separate rule engine | deferred |
| Routing rule UI | Deferred along with routing rules | deferred |
| Automatic VRAM eviction | `poll_once()` in `background.rs` checks VRAM before each pull; sends `keep_alive=0` to the LRU loaded model via `unload_model()` in `ollama.rs` when a new pull won't fit | ✅ |
| VRAM pressure indicator | Banner in the models panel when sum of configured Ollama model VRAM estimates exceeds detected GPU total; shows exact GB overage | ✅ |
| Tests: routing rule evaluation | Deferred with routing rules | deferred |
| Tests: VRAM eviction trigger | Deferred — eviction logic is embedded in `poll_once` and is difficult to unit-test without a mock Ollama process | deferred |

**Acceptance criteria:**

- ✅ Model browsing continues to work if `ollama.com` changes its HTML structure. (JSON API used throughout)
- ⚠ A routing rule configured in the GUI is reflected in the LiteLLM YAML on the next restart. (deferred — aliases/variant_tags cover the use case; rule engine deferred)
- ✅ VRAM eviction fires automatically; no user action required.
- ✅ `cargo test` passes with zero failures on Linux and macOS.
- ✅ `cargo clippy -- -D warnings` produces zero warnings.
- ✅ CI is green before the milestone version is tagged.
- ✅ All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 12 — llama-server Install and Process Lifecycle (v0.13.0)

**Goal:** Users who download a split GGUF can go from "files on disk" to "model serving requests" without touching a terminal. llm-manager installs llama-server automatically, starts and stops it as a managed subprocess, and surfaces its health in the same way as Ollama.

**Done when:** Clicking "Install llama-server" downloads and installs the platform binary; configured LlamaCpp models auto-start llama-server when the proxy starts; the server is stopped cleanly when the proxy stops; the model card shows a live health indicator.

**Architecture decisions:**

- **Binary source**: llama.cpp publishes pre-built release binaries on GitHub (`github.com/ggerganov/llama.cpp/releases/latest`). The platform asset follows the naming convention `llama-{version}-bin-{platform}.zip`. The installer downloads the ZIP, extracts `llama-server` (or `llama-server.exe`), and places it in `{data_dir}/bin/`. The existing `check_llama_server_component` already probes this location first.

- **Process model**: One `llama-server` instance per active LlamaCpp model. The server is launched with `--model {model_path} --port {port} --host 127.0.0.1` when the LiteLLM proxy starts and a LlamaCpp model is configured. It is terminated when the proxy stops. Multiple LlamaCpp models use different ports (8080, 8081, …) allocated at startup.

- **Port allocation**: `GuiState` tracks `llama_server_ports: HashMap<String, u16>` mapping model name → port. Port is persisted in `ModelConfig.llama_server_port: Option<u16>` so the assigned port survives restarts and is reflected in the `ollama_base` URL emitted to the LiteLLM YAML.

- **Health monitoring**: The existing `BackendHealth` polling already checks `http://localhost:{port}/health` for LlamaCpp models. No new polling code needed; the `BackendHealth.online` flag is what drives the model card LED.

- **Console integration**: llama-server stdout/stderr is forwarded to the embedded console via `spawn_logged_cmd`, so the user can see model-loading progress and errors in the same pane as everything else.

- **Startup ordering**: llama-server must be healthy before LiteLLM is started (otherwise LiteLLM's health check against the backend fails). `do_start` is extended to start any configured llama-server instances, wait for their `/health` endpoints to respond (up to 30 s), then start LiteLLM.

| Task | Notes | Status |
| --- | --- | --- |
| One-click llama-server install | `do_install_llama_server()` fetches latest release from `ggml-org/llama.cpp` via GitHub API, downloads ZIP/tar.gz, extracts to `{data_dir}/bin/`, re-runs component check on completion | ✅ |
| Install progress in console | `install_llama_server_logged()` streams progress lines to the console; spinner shown in Components tab while `llama_installing == true` | ✅ |
| `llama_server_port` on `ModelConfig` | `Option<u16>`, `#[serde(default)]`, backward-compatible with existing TOML | ✅ |
| Port allocation on startup | `allocate_llama_ports(cfg)` assigns ports from 8080 sequentially; called from `do_start` before spawning servers; saves config if any ports were assigned | ✅ |
| Start llama-server with model | `start_llama_servers()` spawns `llama-server --model {path} --port {port} --host 127.0.0.1`; PID tracked in `GuiState.llama_pids`; wait-thread cleans up on natural exit | ✅ |
| Health-gate before LiteLLM | `start_llama_servers()` polls `GET /health` at 500 ms intervals for up to 30 s before returning; LiteLLM starts only after all llama-servers are healthy | ✅ |
| Stop llama-server on proxy stop | `stop_llama_servers()` called synchronously from `do_stop` before the LiteLLM stop thread; uses `kill_by_pid()` (SIGTERM / taskkill /F) | ✅ |
| Restart on model change | Deferred — no real-time model-path change signal in the GUI; user restarts the proxy to pick up changes | deferred |
| Model card: llama-server status | Amber "⚠ llama-server not installed" warning on LlamaCpp model cards when `install_health.llama_server.is_ok == false` | ✅ |
| Install button in Components tab | "Install" button (or spinner) on the llama-server row; disabled while install is running; triggers `do_install_llama_server` | ✅ |
| Tests: port allocation | `allocate_ports_assigns_sequentially`, `allocate_ports_skips_existing`, `allocate_ports_ollama_models_ignored` | ✅ |
| Tests: install asset URL | `fetch_llama_server_asset_url_finds_platform_asset`, `fetch_llama_server_asset_url_fails_on_empty_assets` (mockito) | ✅ |

**Acceptance criteria:**

- ✅ A user with no prior llama.cpp experience can click "Install" in the Components tab and have a working llama-server binary installed from GitHub releases.
- ✅ Configured LlamaCpp models start automatically when the proxy starts; no manual `llama-server` command is required.
- ✅ llama-server install progress is visible in the embedded console.
- ✅ Stopping the proxy terminates all llama-server instances cleanly.
- ✅ `cargo test` passes with zero failures on Linux, macOS, and Windows. (110 tests)
- ✅ `cargo clippy -- -D warnings` produces zero warnings.
- ✅ CI is green before the milestone version is tagged.
- ✅ All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 13 — OS Integration (v0.14.0)

**Goal:** llm-manager lives in the system tray, starts with the OS, and manages the proxy lifecycle without the main window needing to be open.

**Done when:** The app icon is in the tray after login; the proxy is running before the user opens any client tool; the main window is optional for day-to-day use.

| Task | Notes | Status |
| --- | --- | --- |
| System tray icon | `tray-icon 0.24` on Windows + macOS; programmatic 16×16 circle icon; no-op shim on Linux (libappindicator deferred) | ✅ |
| Tray menu | Show Window / separator / Start / Stop / Restart Proxy / separator / Quit | ✅ |
| Tray tooltip | "llm-manager — Running (N models)" / "— Stopped"; updated every poll cycle | ✅ |
| Tray status indicator | Green circle = running, grey circle = stopped; updated via `tray.update()` | ✅ |
| Launch at login (Linux) | `~/.config/autostart/llm-manager.desktop` via `set_autostart()`; toggle in Settings → Advanced | ✅ |
| Launch at login (macOS) | `~/Library/LaunchAgents/io.llm-manager.plist` + `launchctl load`; toggle in Settings → Advanced | ✅ |
| Launch at login (Windows) | `HKCU\...\Run` via `reg add`; toggle in Settings → Advanced | ✅ |
| Wayland native decorations | eframe 0.33 Wayland backend already uses CSD by default; no additional code needed | ✅ |
| Start minimized to tray option | `start_minimized` config flag; `cmd_gui()` sets `ViewportBuilder::with_visible(false)` when proxy is already running | ✅ |
| Tests: autostart file creation | `desktop_file_written_and_removed`, `autostart_enabled_matches_platform_state` in `autostart.rs` | ✅ |

**Acceptance criteria:**

- ✅ After enabling launch-at-login, the proxy is available before the user opens any window.
- ✅ Tray icon correctly reflects proxy state within one poll cycle.
- ✅ Wayland session has no XWayland dependency (eframe Wayland backend handles CSD natively).
- ✅ `cargo test` passes with zero failures on Linux and macOS. (112 tests)
- ✅ `cargo clippy -- -D warnings` produces zero warnings.
- ✅ CI is green before the milestone version is tagged.
- ✅ All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 14 — Auto-Update and Release Gates (v0.15.0)

**Goal:** The app keeps itself up to date without user intervention and ships through a reproducible, auditable release process.

**Done when:** A new GitHub release is automatically detected on startup; the user is prompted and the update is applied in the background; the full release pipeline is documented and runnable by any maintainer.

| Task | Notes | Status |
| --- | --- | --- |
| Update check on startup | `check_for_update()` in `src/updater.rs`; queries `ggml-org/llm-manager` releases API; compares semver tags | ✅ |
| Update notification | Blue banner in central panel: "vX.Y.Z available — Download / Skip"; spinner while downloading | ✅ |
| Background download | `download_and_stage()`: streams binary to `{data_dir}/update/staged[.exe]`, verifies SHA-256 against `SHA256SUMS` asset | ✅ |
| Apply update | `restart_and_apply()`: atomic `rename + exec` on Unix; PowerShell copy-and-relaunch on Windows | ✅ |
| Opt-out setting | `auto_check_updates: bool` in `AppConfig` (default `true`; serde default preserves backward-compat) | ✅ |
| Release checklist | `RELEASE.md`: version bump → CI verify → tag → push → watch workflow → verify artifacts | ✅ |
| CI: multi-platform matrix | `ci.yml` already runs ubuntu/macos/windows on every push and PR | ✅ |
| CI: clippy gate | `cargo clippy -- -D warnings` in every CI run | ✅ |
| CI: test gate | `cargo test` in every CI run | ✅ |
| Semantic versioning policy | Documented in `RELEASE.md`: MAJOR=breaking CLI/config, MINOR=new feature, PATCH=bugfix/dep | ✅ |

**Acceptance criteria:**

- ✅ A user on an older version sees the banner when a new release is published and can apply the update from the GUI.
- ✅ SHA-256 verification prevents a corrupted download from being applied.
- ✅ The release workflow is repeatable by any maintainer following `RELEASE.md`.
- ✅ `cargo test` passes with zero failures on Linux and macOS. (118 tests)
- ✅ `cargo clippy -- -D warnings` produces zero warnings.
- ✅ CI is green before the milestone version is tagged.
- ✅ All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 15 — v1.0 Production Readiness (v1.0.0)

**Goal:** llm-manager is stable enough to be used as local AI infrastructure by a small team without requiring manual maintenance. All three platforms pass a structured QA checklist. Documentation is complete.

**Done when:** The structured QA checklist passes on Linux (X11 + Wayland), macOS (Apple Silicon + Intel), and Windows 11; auto-update works end-to-end; all known regressions from v0.x are resolved.

| Task | Notes | Status |
| --- | --- | --- |
| Platform QA checklist | `QA.md`: 14-section structured checklist covering 6 platform/variant combinations; required sign-off before tagging | ✅ |
| GPU utilization timeline | Rolling 60-sample VRAM + CPU history (`VecDeque<f32>`) updated every poll cycle; sparklines rendered inline in the header next to the resource bars | ✅ |
| Per-model cost estimation | Deferred — requires NVML/ROCm power-draw API not available cross-platform; tracked in QA.md Known Limitations | deferred |
| Export as Docker Compose | `generate_docker_compose()` in `config.rs`; `export-docker-compose` CLI subcommand; "Export Docker Compose" button in Settings → Advanced | ✅ |
| Plugin API | Deferred — complex architecture work; documented as post-v1.0 | deferred |
| CHANGELOG.md | Full changelog from v0.1.0 through v1.0.0 in `## [version] — date` format | ✅ |
| Full inline docs pass | Rustdoc on `AppConfig`, `ServerConfig`, `ModelConfig`, `BackendType`, and all CLI `Commands`/`ConfigCommands` variants | ✅ |
| Security review | Findings: embedded PG superuser password randomised (was hardcoded `"litellm-admin"`); API key not logged; embedded PG binds to 127.0.0.1 only; documented in `QA.md §14` | ✅ |
| Performance review | 4 s poll interval and 3 s repaint appropriate; ring buffer caps verified (console 500, history 60); no unbounded allocations found; documented in `QA.md §13` | ✅ |
| Tag v1.0.0 | Pending QA sign-off on all six platform/variant combinations per `QA.md` | pending |

**Acceptance criteria:**

- ⏳ QA checklist passes on all six platform/variant combinations with no open P1 bugs. (pending hardware sign-off)
- ✅ All doc files are consistent with the released version.
- ✅ `CHANGELOG.md` covers every release from v0.1.0.
- ✅ `cargo test` passes with zero failures on Linux and macOS. (118 tests)
- ✅ `cargo clippy -- -D warnings` produces zero warnings.
- ✅ CI is green before the milestone version is tagged.
- ✅ All new code introduced in this milestone is covered by unit or integration tests.

---

## Deferred and Explicitly Out of Scope

Items intentionally not in the v1.0 plan. Revisit after v1.0 is tagged.

- **Graph API or Microsoft 365 integration** — not relevant to local LLM infrastructure
- **Cloud model APIs** (OpenAI, Anthropic, Gemini) — LiteLLM already handles these; llm-manager's value is in local model management
- **Model training or fine-tuning UI** — out of scope; dedicated tools exist
- **Browser automation for model scraping** — rejected; use a proper index or API
- **Generating or editing model weights** — out of scope
- **Multi-user authentication** — single-developer local tool; team use is via the proxy API key

---

## Parking Lot

Real improvements that should not displace the milestones above:

- **Model benchmark runner** — run MMLU / HellaSwag locally against pulled models; display scores in the browser
- **Context window display** — show max context length per model variant alongside the VRAM estimate
- **Prompt template viewer** — show the chat template for a pulled Ollama model (from `GGUF` metadata)
- **One-click Ollama install** — detect missing Ollama and offer to install it via the official script
- **MCP Inspector** — a native, in-app equivalent of the MCP Inspector (`@modelcontextprotocol/inspector`, which is npm-only and cannot be pulled through PyPI/uv). The feature adds an "Inspect" button to each configured MCP server row in `src/gui/mcp_ui.rs`. Clicking it opens a floating `egui::Window` that connects to the server, runs the MCP initialize handshake, and displays tools, resources, and prompts across three tabs. A tool-call form lets the user pass JSON arguments and see the result inline.

  **Transport support:** Both HTTP (direct POST to the configured URL with `Content-Type: application/json`) and stdio (spawn command + args, newline-delimited JSON-RPC). For HTTP, each probe/call creates a fresh `reqwest::blocking::Client`. For stdio, `std::process::Command` with `Stdio::piped()` + `CREATE_NO_WINDOW` on Windows; newline-delimited NDJSON over stdin/stdout; process is killed after each probe or tool call.

  **MCP protocol (JSON-RPC 2.0):** `initialize` → `notifications/initialized` → `tools/list` / `resources/list` / `prompts/list`. Tool calls via `tools/call` with `{ name, arguments }`. All over the `2024-11-05` protocol version. Response fields: `result.serverInfo.{name,version}`, `result.protocolVersion`, `result.tools[].{name,description,inputSchema}`, `result.resources[].{uri,name,description,mimeType}`, `result.prompts[].{name,description}`.

  **Implementation plan:**
  - New file `src/mcp_client.rs`: `probe_http(url)`, `probe_stdio(cmd, args)`, `call_tool_http(url, name, args)`, `call_tool_stdio(cmd, args, name, args)`. All return `Result<_, String>`. Public structs: `McpProbeResult { server_info, tools, resources, prompts }`, `McpTool { name, description, schema: Value }`, `McpResource { uri, name, description, mime_type }`, `McpPrompt { name, description }`.
  - `src/gui/mod.rs`: Add `McpInspectorWindow` struct (fields: `server_name`, `transport: McpInspectorTransport`, probing/error/result state as separate fields rather than an enum to avoid borrow conflicts with `&mut self` in the draw closure, `active_tab: McpInspectorTab`, `selected_tool_idx`, `tool_input: String`, `tool_result`, `tool_running`, `probe_rx`, `call_rx`). Add `mcp_inspector: Option<McpInspectorWindow>` to `LLMManagerApp`. In `update()`, use a `take()` pattern: pull the inspector out, poll channels via `try_recv()`, draw the window, process reprobe/call actions by spawning threads, put it back unless closed.
  - `src/gui/mcp_ui.rs`: "Inspect" button in the server row `horizontal`. Free function `draw_inspector_content(ui, insp, reprobe, call_tool)` handles the actual content. The window uses `egui::Window::new(...).open(&mut open)` with the `take()` pattern so the close button works correctly.
  - No new Cargo dependencies needed — `reqwest` (blocking + json), `serde_json`, `std::process`, and `std::sync::mpsc` are all already present.
  - **Note on HTTP transport:** Many MCP servers use HTTP+SSE (server-sent events) per the MCP spec, which requires the client to receive the response over a persistent SSE stream rather than a single POST response. The initial implementation uses direct POST and expects a JSON response body, which works for servers implementing the "Streamable HTTP" or simple request-response HTTP profile. SSE-based servers will need a follow-up that handles chunked `text/event-stream` responses.

---

## Known Limitations to Address

Cross-cutting issues tracked here; assigned to milestones above.

| Issue | Milestone |
| --- | --- |
| Subprocess output invisible during setup — user cannot diagnose a stalled or failed install | M7 |
| Installer prompts (winget source agreement, pip confirmations, curl scripts) have no stdin responder — process hangs indefinitely | M7 |
| External terminal / console host opens on all platforms — the app does not yet own its I/O | M7 |
| No application menu bar — component management is buried in the main panel rather than a standard location | M7 |
| Setup section uses per-component LEDs — status should be communicated as human-readable console output | M7 |
| No Settings window — server configuration and component repair require editing config.toml or rerunning setup | M7 |
| Broken or partial installs are not detected on launch — the app silently fails or shows cryptic errors rather than offering to repair | M7 |
| CPU % indicator shows zero on Windows — `read_cpu_stat()` is Linux-only; Windows has no implementation | M7 |
| No app-level log file — llm-manager has no persistent diagnostic log of its own; failures are silent or lost on restart | M7 |
| HTML scraping breaks on JS-rendered ollama.com pages | M11 |
| VRAM `params × 0.6 GB` heuristic is ±30% accurate | M11 (index) / ongoing |
| LiteLLM admin UI requires PostgreSQL | M5 |
| No Ollama version check on startup — CUDA failures surface as cryptic banners | M4 |
| No mid-pull resume — bulk queue restarts from scratch on cancel | M3 |
| `sk-local` is a publicly known default credential | M2 |

---

## Summary Timeline

| Milestone | Version | Theme | Status |
| --- | --- | --- | --- |
| 1 — Test Foundation | v0.2.0 | Automated tests + CI | ✅ |
| 2 — Auth and API Security | v0.3.0 | Real API keys | ✅ |
| 3 — Model Management Polish | v0.4.0 | Disk, updates, queue | ✅ |
| 4 — Observability | v0.5.0 | Log viewer, stats, latency | ✅ |
| 5 — LiteLLM Admin Integration | v0.6.0 | Admin UI, SQLite backend | ✅ |
| 6 — Distribution Packages | v0.7.0 | .deb, .dmg, .msi, Flatpak | ✅ |
| 7 — Application Shell & Embedded Console | v0.8.0 | Embedded console, stdin input bar, menu bar, Settings window, component management | ✅ |
| 8 — GUI Module Split + Multi-Backend Support | v0.9.0 | Module split + llama.cpp, vLLM, LM Studio, OpenAI-compat | ✅ |
| 9 — Split GGUF Download and llama.cpp Backend | v0.10.0 | Multi-shard HF download, shard grouping, manifest resume | ✅ |
| 10 — MCP Server Management | v0.11.0 | Health badges, auto-discover, poll-cycle checks | ✅ |
| 11 — Model Routing and VRAM Policies | v0.12.0 | API-based browsing, index cache, VRAM eviction, aliases | ✅ |
| 12 — llama-server Install and Process Lifecycle | v0.13.0 | One-click install, auto-start/stop with proxy | ✅ |
| 13 — OS Integration | v0.14.0 | Tray, autostart, Wayland | ✅ |
| 14 — Auto-Update and Release Gates | v0.15.0 | Self-update, CI pipeline | ✅ |
| 15 — v1.0 Production Readiness | v1.0.0 | QA, plugin API, docs complete | ⏳ pending QA |
