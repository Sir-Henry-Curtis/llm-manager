# Architecture — llm-manager

## Overview

llm-manager is a single Rust binary that manages two external processes (Ollama and LiteLLM) and exposes their combined functionality through a native egui GUI and a Clap CLI.

```text
┌─────────────────────────────────────────────────────┐
│                   llm-manager binary                │
│                                                     │
│  ┌─────────┐   ┌──────────────────────────────────┐ │
│  │   CLI   │   │            GUI (egui)            │ │
│  │ (Clap)  │   │                                  │ │
│  └────┬────┘   │  ┌──────────┐  ┌──────────────┐  │ │
│       │        │  │ GuiState │  │LLMManagerApp │  │ │
│       │        │  │(Arc<Mutex│  │  (eframe App)│  │ │
│       │        │  └────┬─────┘  └──────┬───────┘  │ │
│       │        │       │               │           │ │
│       └────────┼───────┴───────────────┘           │ │
│                │               │                   │ │
│        ┌───────┴───────────────┴──────────┐        │ │
│        │          Core modules            │        │ │
│        │  ollama · process · gpu          │        │ │
│        │  config · setup · health         │        │ │
│        └──────────────┬───────────────────┘        │ │
└───────────────────────┼─────────────────────────────┘
                        │
          ┌─────────────┼──────────────┐
          │             │              │
    ┌─────▼─────┐ ┌─────▼─────┐ ┌─────▼──────────────┐
    │  Ollama   │ │ LiteLLM   │ │ ollama.com /        │
    │:11434     │ │ process   │ │ huggingface.co APIs │
    └───────────┘ └───────────┘ └─────────────────────┘
```

## Companion docs

This file is the high-level map. More specific maintenance rules live in:

- [GUI State and Threading](GUI_STATE_AND_THREADING.md)
- [Process and Console I/O](PROCESS_AND_CONSOLE_IO.md)
- [Config and LiteLLM YAML](CONFIG_AND_LITELLM_YAML.md)
- [Provider Integrations](PROVIDER_INTEGRATIONS.md)
- [Observability and Stats](OBSERVABILITY_AND_STATS.md)
- [Security Model](SECURITY_MODEL.md)
- [Release and Packaging](RELEASE_AND_PACKAGING.md)

## Module map

| Module | Responsibility |
| --- | --- |
| `main.rs` | CLI definition (Clap), entry point, command dispatch |
| `gui.rs` | egui application, all UI rendering, shared state, background thread orchestration |
| `config.rs` | `AppConfig` (TOML), `ModelConfig`, `McpServerConfig`, LiteLLM YAML generation, filesystem paths |
| `ollama.rs` | Ollama HTTP API client, HuggingFace Hub client, registry scraping, model pull/delete/list, VRAM estimation |
| `process.rs` | LiteLLM process lifecycle (start/stop/restart/status), PID file management |
| `gpu.rs` | GPU detection via `nvidia-smi` / `rocm-smi`, `GpuInfo` struct |
| `health.rs` | LiteLLM API health check (GET `/health`) |
| `setup.rs` | `uv` download, venv creation, `litellm` pip installation |

## GUI architecture

The GUI is built on [egui](https://github.com/emilk/egui) 0.33 / [eframe](https://github.com/emilk/egui/tree/master/crates/eframe) 0.33, using the immediate-mode rendering model. Every frame is a pure function of the current state.

### Shared state

```text
LLMManagerApp
├── state: Arc<Mutex<GuiState>>   ← shared with all background threads
├── config: AppConfig              ← authoritative config; mutated by &mut self actions
└── cpu_warning_modal: Option<..>  ← modal dialog state
```

`GuiState` holds all observable state: model statuses, poll results, registry search results, HuggingFace results, GPU info, and deferred action slots. It is the only value that crosses the thread boundary.

### Deferred action pattern

egui draw closures take `&self`, not `&mut self`. Actions that require mutating `self` (adding a model, switching sizes, removing a model) are deferred:

1. During draw: set `state.pending_*` field inside the `Arc<Mutex<GuiState>>`
2. In `update()`: take the pending value, call the `&mut self` method

This avoids holding the mutex lock across a network or disk operation.

### Background threads

All blocking operations run on `std::thread::spawn` threads. There is no async runtime. Threads communicate back to the UI by:

1. Locking `Arc<Mutex<GuiState>>` and writing their result
2. Calling `ctx.request_repaint()` to wake the UI thread

**Polling thread** (`start_status_polling`): runs every 4 seconds, checks LiteLLM health, Ollama status, local model list, loaded models, and GPU info.

**Tags fetch threads** (`fetch_tags_parallel`): one thread per model in Ollama search/popular results, fetches size tags and description from ollama.com concurrently.

**HF file fetch threads** (`fetch_hf_files_parallel`): one thread per model in HuggingFace search/popular results, fetches the GGUF file list from the HF API concurrently.

**Model tags fetch** (`start_model_tags_fetch`): one thread per configured model at startup; fetches available registry tags and descriptions.

**Pull/delete threads**: one per active operation; report progress via `ModelStatus::Pulling { fraction, text }`.

## Config flow

```text
config.toml (TOML)
      │
      ▼
AppConfig::load()
      │
      ▼
generate_litellm_yaml()  →  litellm_config.yaml  →  LiteLLM process
```

The TOML config is the source of truth. The YAML is regenerated on every start/restart and is never edited directly.

File locations (Linux):

```text
~/.local/share/llm-manager/
├── config.toml          ← user-editable app config
├── litellm_config.yaml  ← generated; do not edit
├── litellm.pid          ← PID of running LiteLLM process
├── litellm.log          ← LiteLLM stdout/stderr
└── .venv/               ← Python virtual environment
```

## Ollama integration

All Ollama communication uses `reqwest::blocking` (synchronous HTTP). The endpoints used:

| Endpoint | Purpose |
| --- | --- |
| `GET /api/tags` | List locally downloaded models |
| `GET /api/ps` | List models currently loaded in VRAM |
| `POST /api/pull` (streaming) | Download a model; progress reported line-by-line |
| `DELETE /api/delete` | Remove a model from local storage |
| `POST /api/generate` with `keep_alive: 0` | Force-unload a model from VRAM |

Registry operations (model browsing) hit `ollama.com` and `registry.ollama.ai`:

| Endpoint | Purpose |
| --- | --- |
| `GET ollama.com/search?q=` | Keyword search; HTML-scraped for `/library/` links |
| `GET ollama.com/library/{model}/tags` | Size tags; HTML-scraped for `x-test-size` attributes |
| `GET ollama.com/library/{model}` | Model description; scraped from `og:description` meta tag |
| `GET ollama.com/api/tags?p=1` | Trending models list (JSON API) |
| `HEAD registry.ollama.ai/v2/library/{model}/manifests/latest` | Confirm model is published |

### VRAM estimation heuristic

Tag strings are parsed for parameter counts using the pattern `<number>b` (billions) or `<number>t` (trillions). Estimated VRAM = `params × 0.6 GB`, approximating 4-bit quantization overhead. This is a lower-bound heuristic; actual usage depends on quantization level, context length, and KV cache.

For HuggingFace GGUF files, VRAM is estimated directly from file size (GGUF file size ≈ loaded VRAM footprint within ~10%).

## HuggingFace Hub integration

HuggingFace models are accessed via the official JSON API — no HTML scraping required. All endpoints return structured JSON and respect the public unauthenticated rate limits.

| Endpoint | Purpose |
| --- | --- |
| `GET huggingface.co/api/models?filter=gguf&sort=downloads` | Popular GGUF models list |
| `GET huggingface.co/api/models?search={q}&filter=gguf` | Keyword search |
| `GET huggingface.co/api/models/{model_id}?blobs=true` | GGUF file list with sizes |

Downloaded models use Ollama's built-in HuggingFace support: the `ollama_model` field is set to `hf.co/{model_id}:{quant}` (e.g. `hf.co/bartowski/Meta-Llama-3.1-8B-Instruct-GGUF:Q4_K_M`). Everything downstream — pull progress, status checks, VRAM monitoring, delete, LiteLLM proxy config — is identical to Ollama-native models.

Quantization labels are extracted from GGUF filenames by pattern matching against known quant identifiers (`Q4_K_M`, `Q8_0`, `IQ3_M`, `BF16`, etc.).

## LiteLLM process management

LiteLLM runs as a child process spawned with `std::process::Command`. Its PID is written to `litellm.pid`. The process is detected as alive by checking whether the PID still exists in the OS process table (via `/proc/{pid}` on Linux or equivalent).

On stop, a `SIGTERM` is sent (Linux/macOS) or `TerminateProcess` is called (Windows). On restart, stop is called first, then start.

## Setup flow

1. Detect whether `uv` exists in the data directory
2. If not, download the appropriate `uv` release binary from GitHub for the current platform/arch
3. Use `uv venv` to create `.venv` inside the data directory
4. Use `uv pip install litellm` to install LiteLLM into the venv
5. Write a sentinel file to mark setup as complete

Setup is idempotent — re-running skips steps that are already complete unless `--force` is passed.

## GPU detection

GPU info is queried by shelling out to `nvidia-smi` (NVIDIA) or `rocm-smi` (AMD) on every poll cycle. This avoids linking against GPU vendor libraries. If neither tool is in PATH, GPU info is `None` and VRAM-based filtering falls back to showing all models.

## Threading model summary

```text
Main thread (egui)
├── Polling thread (loop, 4s interval)
├── Ollama popular fetch thread (once at startup)
│   └── N tag-fetch threads (one per popular model)
├── HuggingFace popular fetch thread (once at startup)
│   └── N file-fetch threads (one per popular HF model)
├── Model tags fetch threads (once at startup, one per configured model)
├── Ollama search thread (on demand)
│   └── N tag-fetch threads (one per result)
├── HuggingFace search thread (on demand)
│   └── N file-fetch threads (one per result)
└── Pull/delete threads (on demand, one per active operation)
```

All threads are detached (`thread::spawn` with no join handle stored). The `Arc<Mutex<GuiState>>` and `egui::Context` clones are the only synchronization primitives.

## Test infrastructure

Tests live in `#[cfg(test)]` modules inside each source file. This gives tests access to private helpers without requiring a separate `[lib]` target.

| Layer | Approach | Dev dependency |
| --- | --- | --- |
| Unit tests | Pure Rust, no I/O — struct methods, pure functions, TOML round-trips | `tempfile` for PID and config path isolation |
| Integration tests | Mock HTTP server started per test on a random port | `mockito = "1"` |
| CI | GitHub Actions matrix on `ubuntu-latest` and `macos-latest` | `.github/workflows/ci.yml` |

Functions that hardcode external URLs (`check_registry_available`, `search_hf_gguf`, `list_hf_repo_files`, etc.) have private `_at(base, ...)` variants that accept the URL as a parameter. The public functions call them with the production URL; tests call them with the `mockito` server URL. No public API surface was changed.
