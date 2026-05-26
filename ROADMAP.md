# Roadmap — llm-manager

## Current State (v0.2.0)

Native egui desktop app that manages a local LiteLLM proxy backed by Ollama. Ships a GPU-aware model browser for both the Ollama registry and HuggingFace Hub (GGUF), a one-click LiteLLM setup flow, proxy lifecycle control (start/stop/restart), a VRAM monitor, per-model size-switching pills, MCP server config, and a full CLI mirror of all GUI operations. 46-test suite covering all critical code paths; CI on Linux and macOS.

**Completed milestones:** M1 (v0.2.0).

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

## Milestone 2 — Auth and API Security (v0.3.0)

**Goal:** Replace the hardcoded `sk-local` API key with a real, user-configurable secret. The proxy is safe to expose on a local network without shipping a known default credential.

**Done when:** A fresh install generates a random key; the user can view and copy it from the GUI; the key can be rotated without restarting manually.

| Task | Notes | Status |
| --- | --- | --- |
| Generate API key on first run | Random 32-byte hex key written to `config.toml` on `AppConfig::default_with_models()` if field is empty | todo |
| Show API key in GUI | Display in Settings tab; masked by default with a reveal toggle | todo |
| Copy-to-clipboard button | One-click copy next to the key field | todo |
| Key rotation | "Regenerate" button in GUI; triggers `config.save` + LiteLLM restart | todo |
| CLI: show key in `config show` | Print redacted key (first 8 chars + `…`) unless `--reveal` flag is passed | todo |
| Propagate to LiteLLM config | `generate_litellm_yaml` writes `general_settings.master_key` from `AppConfig.api_key` | todo |
| Per-model key scoping | Issue named virtual keys per model group in LiteLLM YAML; configure in GUI | todo |
| Tests: key generation | `default_with_models()` produces a non-empty, unique key on each call | todo |
| Tests: YAML propagation | `generate_litellm_yaml` includes `master_key` matching the config | todo |

**Acceptance criteria:**

- No installation ships with `sk-local` as the active key unless the user explicitly sets it.
- The GUI allows a non-technical user to find and copy their API key without editing TOML.
- Rotating the key does not require manually restarting the proxy.
- `cargo test` passes with zero failures on Linux and macOS.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 3 — Model Management Polish (v0.4.0)

**Goal:** Users can see how much disk their models consume, know when updates are available, and queue multiple downloads without babysitting each one.

**Done when:** Disk usage is visible per model and in total; stale models are badged; the download queue handles multiple pending pulls correctly.

| Task | Notes | Status |
| --- | --- | --- |
| Disk usage per model | Read from `GET /api/tags` `size` field; display in model card | todo |
| Total disk usage indicator | Summed in the sidebar or status bar; formatted as GB | todo |
| Model update detection | Compare local manifest digest from `GET /api/tags` against `HEAD registry.ollama.ai/v2/library/{model}/manifests/{tag}`; badge stale models | todo |
| "Update available" badge | Yellow badge on model card when digest mismatch detected; click to pull latest | todo |
| Bulk download queue | `pending_pulls: VecDeque<PullRequest>` in `GuiState`; one active pull at a time; queue depth shown in status bar | todo |
| Queue UI | Draggable queue list in a sidebar or modal; remove pending items; pause active item | todo |
| Download cancel | Send cancel signal to active pull thread; clean up partial data | todo |
| Tests: digest comparison logic | Unit test for manifest digest parsing and comparison | todo |
| Tests: queue ordering | Queue dequeue-on-completion logic tested without network | todo |

**Acceptance criteria:**

- Users can see total model storage without leaving the app.
- Stale models are flagged automatically on every poll cycle.
- A user can queue three models and walk away; they download sequentially without intervention.
- Canceling a download does not leave the model in a broken partial state.
- `cargo test` passes with zero failures on Linux and macOS.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 4 — Observability (v0.5.0)

**Goal:** When something goes wrong — a slow response, a stalled request, an error — the user can diagnose it from inside the app without grepping log files or opening a terminal.

**Done when:** A user can identify the cause of any failed or slow API call using only the GUI, and view aggregate usage stats across their configured models.

| Task | Notes | Status |
| --- | --- | --- |
| Request log pane | Collapsible pane tailing `litellm.log`; auto-scroll; configurable line limit | todo |
| Log level filter | Toggle filter buttons for INFO / WARNING / ERROR in the log pane | todo |
| Model filter | Filter log pane to lines mentioning a specific configured model | todo |
| Per-model stats (SQLite) | `llm_stats.db` in data dir; schema: `(model, date, requests, tokens_in, tokens_out, latency_ms_p50, latency_ms_p95)` | todo |
| LiteLLM log parser | Background thread parses structured LiteLLM log lines; writes rows to SQLite | todo |
| Stats display in model card | Request count, total tokens, p50/p95 latency shown below each configured model | todo |
| Latency sparkline | Rolling sparkline of last N request latencies drawn with `egui::Painter` | todo |
| Ollama error surfacing | Detect CUDA init failures, OOM events, version mismatch strings in Ollama log; show banner | todo |
| Tests: log parser | Unit tests for parsing INFO, WARNING, ERROR log line formats | todo |
| Tests: stats aggregation | SQLite insert + query round-trip; p50/p95 calculation | todo |

**Acceptance criteria:**

- Log pane updates live without the user refreshing or reopening the window.
- Per-model stats persist across app restarts.
- CUDA failures surface as a human-readable banner within one poll cycle.
- All log parsing and stats logic is covered by unit tests.
- `cargo test` passes with zero failures on Linux and macOS.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 5 — LiteLLM Admin Integration (v0.6.0)

**Goal:** Expose LiteLLM's built-in admin UI and lower the barrier to its PostgreSQL requirement.

**Done when:** A user can open the LiteLLM admin UI from the app with one click; SQLite works as a stats backend without requiring PostgreSQL.

| Task | Notes | Status |
| --- | --- | --- |
| "Open Admin UI" button | Opens `http://localhost:{port}/ui` in the default browser; disabled with tooltip when LiteLLM is stopped | todo |
| PostgreSQL config UI | Optional `database_url` field in Settings; shown with a note that it enables the full admin UI | todo |
| SQLite LiteLLM backend | Research LiteLLM's `--database_url sqlite:///…` support; document whether it enables the admin UI subset | todo |
| Admin UI health indicator | Poll `/ui` endpoint; show green/yellow badge in the main toolbar | todo |
| Admin UI docs | In-app tooltip explaining what the admin UI provides and what requires PostgreSQL | todo |

**Acceptance criteria:**

- A user with no database can open a minimal admin UI or receive a clear explanation of what requires PostgreSQL.
- The admin UI button is always visible but clearly disabled when the proxy is not running.
- `cargo test` passes with zero failures on Linux and macOS.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 6 — Distribution Packages (v0.7.0)

**Goal:** Any developer on Linux, macOS, or Windows can install llm-manager from a package without compiling from source.

**Done when:** A binary package is available on each platform; the CI pipeline builds and publishes it on every tagged release.

| Task | Notes | Status |
| --- | --- | --- |
| Linux `.deb` package | `cargo-deb`; sets `Depends: ollama`; installs desktop entry and icon | todo |
| Linux `.rpm` package | `cargo-generate-rpm`; same metadata as `.deb` | todo |
| Flatpak | `org.llm_manager.llm-manager` manifest; sandbox allows network + home dir access for model files | todo |
| macOS `.dmg` | `cargo-bundle` + `create-dmg`; code-signed and notarized for Gatekeeper | todo |
| Homebrew tap | `homebrew-llm-manager` tap repo; formula downloads signed binary from GitHub Releases | todo |
| Windows `.msi` | WiX toolset; adds to Start menu; adds `llm-manager` to PATH | todo |
| GitHub Actions release workflow | Triggered on `v*` tag; builds all platforms in matrix; uploads artifacts; publishes GitHub Release | todo |
| Semantic versioning policy | Document in README: `MAJOR.MINOR.PATCH`; breaking CLI changes bump MAJOR | todo |

**Acceptance criteria:**

- Each platform package installs without a Rust toolchain.
- The CI release workflow runs unattended and produces signed artifacts.
- A `brew install llm-manager/tap/llm-manager` command works on macOS.
- `cargo test` passes with zero failures on Linux and macOS.
- `cargo clippy -- -D warnings` produces zero warnings.
- CI is green before the milestone version is tagged.
- All new code introduced in this milestone is covered by unit or integration tests.

---

## Milestone 7 — Multi-Backend Support (v0.8.0)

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

## Milestone 8 — MCP Server Management (v0.9.0)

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

## Milestone 9 — Model Routing and VRAM Policies (v0.10.0)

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

## Milestone 10 — OS Integration (v0.11.0)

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

## Milestone 11 — Auto-Update and Release Gates (v0.12.0)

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

## Milestone 12 — v1.0 Production Readiness (v1.0.0)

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
| HTML scraping breaks on JS-rendered ollama.com pages | M9 |
| VRAM `params × 0.6 GB` heuristic is ±30% accurate | M9 (index) / ongoing |
| LiteLLM admin UI requires PostgreSQL | M5 |
| No Ollama version check on startup — CUDA failures surface as cryptic banners | M4 |
| No mid-pull resume — bulk queue restarts from scratch on cancel | M3 |
| `sk-local` is a publicly known default credential | M2 |

---

## Summary Timeline

| Milestone | Version | Theme | Status |
| --- | --- | --- | --- |
| 1 — Test Foundation | v0.2.0 | Automated tests + CI | ✅ |
| 2 — Auth and API Security | v0.3.0 | Real API keys | todo |
| 3 — Model Management Polish | v0.4.0 | Disk, updates, queue | todo |
| 4 — Observability | v0.5.0 | Log viewer, stats, latency | todo |
| 5 — LiteLLM Admin Integration | v0.6.0 | Admin UI, SQLite backend | todo |
| 6 — Distribution Packages | v0.7.0 | .deb, .dmg, .msi, Flatpak | todo |
| 7 — Multi-Backend Support | v0.8.0 | llama.cpp, vLLM, LM Studio | todo |
| 8 — MCP Server Management | v0.9.0 | Health checks, auto-discover | todo |
| 9 — Model Routing and VRAM Policies | v0.10.0 | Routing rules, eviction, index | todo |
| 10 — OS Integration | v0.11.0 | Tray, autostart, Wayland | todo |
| 11 — Auto-Update and Release Gates | v0.12.0 | Self-update, CI pipeline | todo |
| 12 — v1.0 Production Readiness | v1.0.0 | QA, plugin API, docs complete | todo |
