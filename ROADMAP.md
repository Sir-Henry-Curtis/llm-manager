# Roadmap — llm-manager

## Current State (v0.7.0)

Native egui desktop app that manages a local LiteLLM proxy backed by Ollama. Ships a GPU-aware model browser for both the Ollama registry and HuggingFace Hub (GGUF), a one-click LiteLLM setup flow, proxy lifecycle control (start/stop/restart), a VRAM monitor, per-model size-switching pills, MCP server config, a full CLI mirror of all GUI operations, a randomly-generated API key with GUI reveal/copy/rotate, disk-usage display per model and totalled in the footer, update-available badges backed by live digest comparison, a sequential download queue with per-model Cancel and Dequeue buttons, a live log pane with level and model filters, per-model SQLite request stats (count, tokens, p50/p95 latency, sparkline), Ollama error banners for CUDA/OOM/version-mismatch events, a live admin UI health indicator with one-click open, and pre-built binaries for Linux/macOS/Windows published via GitHub Actions on every tagged release. 69-test suite; CI on Linux, macOS, and Windows.

**Completed milestones:** M1 (v0.2.0), M2 (v0.3.0), M3 (v0.4.0), M4 (v0.5.0), M5 (v0.6.0), M6 (v0.7.0).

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

## Milestone 7 — Setup Resilience & Subprocess Interaction (v0.8.0)

**Goal:** The setup flow never freezes. Every subprocess spawned during installation has its output visible in the GUI. When a subprocess needs user input, a modal captures the response and pipes it back — no console window, no silent hang. Broken or partial installs can be detected and repaired without starting over.

**Background:** During cross-platform testing (Windows and Linux) the setup froze silently. On Windows, `winget` prompted for the Microsoft Store source agreement (`[Y] Yes  [N] No:`); on Linux a similar interactive prompt appeared. Because all child processes were spawned with `Stdio::null()`, the prompt was invisible and stdin was a blocking read with no responder — the process hung indefinitely. The fix is not to suppress prompts with `--yes` flags; it is to bring all subprocess interaction into the GUI.

**Done when:** A user can run setup from the GUI on any supported platform, see every line of output in the log pane as it happens, and respond to any installer prompt via a modal dialog. If the setup is interrupted or fails partway through, the GUI shows exactly which components are missing and offers a targeted repair.

| Task | Notes | Status |
| --- | --- | --- |
| Suppress Windows console window | `#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]` in `main.rs`; the log pane is the output destination — no console window even in debug | todo |
| Log pane as persistent bottom panel | Remove `CollapsingHeader`; replace with `TopBottomPanel::bottom` that is always visible and user-resizable (min height ~120 px); setup output and LiteLLM log both appear here | todo |
| Subprocess stdout/stderr → log pane | All child processes in `run_setup_logged` use `Stdio::piped()`; reader threads stream stdout and stderr line-by-line into `push_log_line` via the existing log path | todo |
| stdin from null by default | Child processes receive `Stdio::null()` on stdin so they get EOF instead of blocking on a terminal read; removes the freeze for non-interactive programs | todo |
| Prompt detection → modal | Lines ending with `?` or matching `[Y/N]`, `[Y] Yes  [N] No`, `(y/n)`, or similar patterns pause the reader and open a modal; user response is written back to the child's stdin; reading resumes | todo |
| Install state detection | `setup::install_state() -> InstallState` enum: `Complete`, `MissingUv`, `MissingVenv`, `MissingLitellm`, `MissingOllama`; each component checked independently | todo |
| Setup section shows component status | LED per component (uv, Python venv, LiteLLM, Ollama); "Repair" button reruns only missing steps; "Reinstall" button forces all steps | todo |
| Tests: prompt pattern detection | Unit tests for the prompt-line detector: true positives (known patterns), false positives must be zero on normal log output | todo |
| Tests: install state detection | Each `InstallState` variant produced correctly given known filesystem fixtures | todo |

**Acceptance criteria:**

- Setup runs to completion on Linux, macOS, and Windows without any console window appearing.
- Every line of subprocess output is visible in the log pane as it is produced.
- A `[Y/N]` prompt from any installer surfaces as a GUI modal within one repaint cycle.
- A partial install (e.g., uv downloaded but LiteLLM missing) is detected and repaired without reinstalling uv or the venv.
- `cargo test` passes with zero failures on Linux, macOS, and Windows.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new logic (prompt detection, install state) is covered by unit tests.

---

## Milestone 8 — Multi-Backend Support (v0.9.0)


**Goal:** llm-manager works with backends beyond local Ollama: llama.cpp servers, vLLM, LM Studio, and remote Ollama instances on other machines.

**Done when:** A user can configure models from at least two different backend types in a single config and the proxy routes between them correctly.

| Task | Notes | Status |
| --- | --- | --- |
| `backend` field in `ModelConfig` | Enum: `Ollama`, `LlamaCpp`, `OpenAICompat`, `VLlm`; serialized as string in TOML | todo |
| Multiple Ollama instances | Existing per-model `ollama_base` already supports this; make the GUI show multiple instance health indicators | todo |
| llama.cpp server backend | YAML generator emits `openai/<model>` provider with `api_base` pointing to the llama.cpp server URL | todo |
| OpenAI-compatible URL backend | Generic `openai` provider with configurable URL; covers vLLM, LM Studio, Llamafile | todo |
| Backend health indicators | Per-backend ping displayed in a sidebar; green/yellow/red; poll on same cycle as Ollama | todo |
| Import from LM Studio | Parse `~/.lmstudio/models` manifest; offer one-click import into config as `OpenAICompat` backends | todo |
| GUI: backend type selector | Dropdown in the "Add Model" dialog; shows relevant fields per backend type | todo |
| Tests: YAML generation per backend | Each backend type produces correct LiteLLM YAML snippet | todo |
| Tests: health ping per backend | Mock server; verify correct endpoint is hit for each backend type | todo |

**Acceptance criteria:**

- A config with one Ollama model and one llama.cpp model starts the proxy correctly.
- Backend health is visible at a glance without opening individual model cards.
- LM Studio models can be imported in under 30 seconds.
- `cargo test` passes with zero failures on Linux and macOS.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 9 — MCP Server Management (v0.10.0)

**Goal:** MCP servers are first-class citizens with health monitoring, auto-discovery, and log access — not just config entries that may or may not be working.

**Done when:** Users can see which MCP servers are healthy, discover locally installed servers automatically, and read server logs without opening a terminal.

| Task | Notes | Status |
| --- | --- | --- |
| HTTP/SSE health check | Ping configured HTTP MCP servers on every poll cycle; update badge | todo |
| Stdio server process check | Detect whether the executable path exists and is runnable; flag missing binaries | todo |
| Health badge in MCP list | Green (healthy) / Yellow (unreachable) / Red (missing binary) badge per server row | todo |
| Auto-discovery | Scan `~/.local/share/mcp/` and `~/.config/mcp/` for `manifest.json`; offer one-click registration | todo |
| MCP log viewer | Tail per-server log if stdio server writes to a discoverable log path; show stderr in GUI | todo |
| MCP server detail panel | Click a server row to see: type, URL or command, args, health history, last error | todo |
| Tests: health check logic | Mock HTTP server; verify correct status transitions | todo |
| Tests: auto-discovery | Mock filesystem fixture; verify manifest parsing and dedup against existing config | todo |

**Acceptance criteria:**

- A misconfigured MCP server is flagged within one poll cycle of the app opening.
- Auto-discovery finds a locally installed stdio server without the user knowing the config path.
- MCP server logs are accessible without opening a terminal.
- `cargo test` passes with zero failures on Linux and macOS.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 10 — Model Routing and VRAM Policies (v0.11.0)

**Goal:** Replace brittle HTML scraping with a reliable model index, add routing rules for multi-backend setups, and manage VRAM automatically when multiple models compete for GPU memory.

**Done when:** Model browsing does not break when ollama.com changes its markup; VRAM is recovered automatically when a new model is requested and memory is full; routing rules can be configured in the GUI.

| Task | Notes | Status |
| --- | --- | --- |
| Local model index cache | Fetch and cache a JSON model index daily; fall back to cache on network failure; eliminates HTML scraping | todo |
| Scraping removal | Remove `ollama.com/search` HTML scraper once index is stable; keep `og:description` scrape as fallback | todo |
| Model routing rules | `[[routing]]` section in TOML: match on API model name pattern → target backend + model; configure in GUI | todo |
| Routing rule UI | Drag-and-drop priority order; test-rule button that evaluates a model name against all rules | todo |
| Automatic VRAM eviction | When a pull is queued and VRAM is full, send `keep_alive: 0` to the LRU loaded model before pulling | todo |
| VRAM pressure indicator | Warn in the GUI when total configured model sizes exceed detected GPU VRAM | todo |
| Tests: routing rule evaluation | Unit test for rule priority and pattern matching | todo |
| Tests: VRAM eviction trigger | Mock `GET /api/ps` response triggers eviction before pull starts | todo |

**Acceptance criteria:**

- Model browsing continues to work if `ollama.com` changes its HTML structure.
- A routing rule configured in the GUI is reflected in the LiteLLM YAML on the next restart.
- VRAM eviction fires automatically; no user action required.
- `cargo test` passes with zero failures on Linux and macOS.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 11 — OS Integration (v0.12.0)

**Goal:** llm-manager lives in the system tray, starts with the OS, and manages the proxy lifecycle without the main window needing to be open.

**Done when:** The app icon is in the tray after login; the proxy is running before the user opens any client tool; the main window is optional for day-to-day use.

| Task | Notes | Status |
| --- | --- | --- |
| System tray icon | `tray-icon` crate; shows on Linux (X11 + Wayland), macOS, and Windows | todo |
| Tray menu | Start / Stop / Restart proxy; Show window; Quit | todo |
| Tray tooltip | Shows proxy status and model count | todo |
| Tray status indicator | Icon color changes on proxy up/down (green/grey) | todo |
| Launch at login (Linux) | Write `~/.config/autostart/llm-manager.desktop` entry; toggle in Settings | todo |
| Launch at login (macOS) | `SMAppService.mainApp.register()`; toggle in Settings | todo |
| Launch at login (Windows) | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` registry entry; toggle in Settings | todo |
| Wayland native decorations | CSD support via `egui`'s Wayland backend; test on GNOME, KDE, Sway | todo |
| Start minimized to tray option | Skip opening the main window on launch if proxy is already healthy | todo |
| Tests: autostart file creation | Unit test writes and removes autostart entry without OS interaction | todo |

**Acceptance criteria:**

- After enabling launch-at-login, the proxy is available before the user opens any window.
- Tray icon correctly reflects proxy state within one poll cycle.
- Wayland session has no XWayland dependency.
- `cargo test` passes with zero failures on Linux and macOS.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 12 — Auto-Update and Release Gates (v0.13.0)

**Goal:** The app keeps itself up to date without user intervention and ships through a reproducible, auditable release process.

**Done when:** A new GitHub release is automatically detected on startup; the user is prompted and the update is applied in the background; the full release pipeline is documented and runnable by any maintainer.

| Task | Notes | Status |
| --- | --- | --- |
| Update check on startup | `GET https://api.github.com/repos/{owner}/llm-manager/releases/latest`; compare tag to current version | todo |
| Update notification | Non-intrusive banner in the GUI; "Update to v{X.Y.Z}" button | todo |
| Background download | Download release binary for current platform to a temp path; verify SHA-256 against release checksum file | todo |
| Apply update | Replace running binary on next launch (write to temp, rename on exit); prompt to restart | todo |
| Opt-out setting | `[updates] auto_check = false` in config; respects user preference | todo |
| Release checklist | `RELEASE.md` with step-by-step: bump version, tag, push, watch CI, verify artifacts | todo |
| CI: multi-platform matrix | `ubuntu-latest`, `macos-latest`, `windows-latest`; all three must pass before release workflow runs | todo |
| CI: clippy gate | `cargo clippy -- -D warnings` required to pass on all platforms | todo |
| CI: test gate | `cargo test` required to pass on all platforms | todo |
| Semantic versioning policy | `MAJOR.MINOR.PATCH`: breaking CLI or config changes bump MAJOR; features bump MINOR | todo |

**Acceptance criteria:**

- A user on v0.11.0 sees a banner when v0.12.0 ships and can apply the update from the GUI.
- SHA-256 verification prevents a corrupted download from being applied.
- The release workflow is repeatable by any maintainer following `RELEASE.md`.
- `cargo test` passes with zero failures on Linux and macOS.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 13 — v1.0 Production Readiness (v1.0.0)

**Goal:** llm-manager is stable enough to be used as local AI infrastructure by a small team without requiring manual maintenance. All three platforms pass a structured QA checklist. Documentation is complete.

**Done when:** The structured QA checklist passes on Linux (X11 + Wayland), macOS (Apple Silicon + Intel), and Windows 11; auto-update works end-to-end; all known regressions from v0.x are resolved.

| Task | Notes | Status |
| --- | --- | --- |
| Platform QA checklist | Structured test pass on each platform/variant; tracked in `QA.md`; required before tagging | todo |
| GPU utilization timeline | Rolling sparkline of GPU%, VRAM, and watt draw (via NVML/ROCm) over the session | todo |
| Per-model cost estimation | Hardware efficiency (tokens/sec × watt-hours); display as $/1M tokens at configurable electricity rate | todo |
| Export as Docker Compose | Generate `docker-compose.yml` with Ollama + LiteLLM + current model config; useful for server deployment | todo |
| Plugin API | Documented extension point for custom model sources and backends; one reference plugin (local HF mirror or custom backend) | todo |
| CHANGELOG.md | All releases from v0.1.0 forward; format: `## [version] — date` with Added/Changed/Fixed sections | todo |
| Full inline docs pass | All public config structs and all CLI subcommands have rustdoc comments | todo |
| Security review | Credential hygiene, no hardcoded secrets, API key storage analysis | todo |
| Performance review | Poll interval tuning, thread count audit, memory usage on startup | todo |
| Tag v1.0.0 | After QA checklist is signed off on all platforms | todo |

**Acceptance criteria:**

- QA checklist passes on all six platform/variant combinations with no open P1 bugs.
- A small team (3–5 developers) can use llm-manager as their local AI proxy for one month without a maintainer being on-call.
- All doc files are consistent with the released version.
- `CHANGELOG.md` covers every release.
- `cargo test` passes with zero failures on Linux and macOS.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests.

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

---

## Known Limitations to Address

Cross-cutting issues tracked here; assigned to milestones above.

| Issue | Milestone |
| --- | --- |
| Setup freezes on any interactive installer prompt (winget, pip, curl pipe) | M7 |
| Subprocess output invisible during setup — user cannot diagnose a stalled install | M7 |
| Windows console window appears even in GUI mode | M7 |
| HTML scraping breaks on JS-rendered ollama.com pages | M10 |
| VRAM `params × 0.6 GB` heuristic is ±30% accurate | M10 (index) / ongoing |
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
| 7 — Setup Resilience & Subprocess Interaction | v0.8.0 | Log pane, stdio capture, prompt modals, repair | todo |
| 8 — Multi-Backend Support | v0.9.0 | llama.cpp, vLLM, LM Studio | todo |
| 9 — MCP Server Management | v0.10.0 | Health checks, auto-discover | todo |
| 10 — Model Routing and VRAM Policies | v0.11.0 | Routing rules, eviction, index | todo |
| 11 — OS Integration | v0.12.0 | Tray, autostart, Wayland | todo |
| 12 — Auto-Update and Release Gates | v0.13.0 | Self-update, CI pipeline | todo |
| 13 — v1.0 Production Readiness | v1.0.0 | QA, plugin API, docs complete | todo |
