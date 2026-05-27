# llm-manager

A native desktop application for managing a local [LiteLLM](https://github.com/BerriAI/litellm) proxy backed by [Ollama](https://ollama.com). It gives developers a single, GPU-aware control panel to browse, download, and configure local language models — then exposes them all through one OpenAI-compatible API endpoint that any client tool can connect to.

## Why it exists

Running local LLMs as serious infrastructure — not just a chat interface — means juggling Ollama model management, a LiteLLM YAML config, a Python virtual environment, process lifecycle, and VRAM budgeting. llm-manager replaces that manual work with a native GUI and a zero-configuration setup flow.

## Features

- **One-click setup** — downloads `uv`, creates an isolated Python venv, and installs LiteLLM automatically
- **Proxy lifecycle** — start, stop, and restart the LiteLLM process from the GUI or CLI
- **Model browser** — search the Ollama registry by keyword; browse popular models filtered to those that fit your GPU
- **GPU-aware filtering** — VRAM estimates derived from model size tags; models too large for your GPU are flagged or hidden
- **Size switching** — click any size pill on a configured model to switch to a different variant; old model is deleted and new one pulled automatically
- **VRAM monitor** — live segmented bar showing Ollama usage vs. other GPU usage vs. free
- **CPU monitor** — live usage bar updated every poll cycle
- **HuggingFace Hub integration** — search and browse popular GGUF models directly from HuggingFace; quant variants shown as clickable pills with live size estimates; GPU-aware filtering
- **MCP server management** — configure HTTP/SSE and stdio MCP servers that LiteLLM exposes to agentic clients
- **Admin UI** — optional database URL (SQLite or PostgreSQL) enables LiteLLM's `/ui` admin interface; live health indicator in the GUI
- **Observability** — live log pane with level and model filters; per-model request count, token totals, p50/p95 latency, sparkline; Ollama CUDA/OOM error banners
- **CLI interface** — all operations are also available as subcommands for scripting and automation

## Installation

### Download a pre-built binary

Download the latest release for your platform from the [Releases page](https://github.com/jlbrian7/llm-manager/releases):

| Platform | File |
| --- | --- |
| Linux (x86_64) | `llm-manager-linux-x86_64` |
| macOS (Apple Silicon) | `llm-manager-macos-arm64` |
| Windows (x86_64) | `llm-manager-windows-x86_64.exe` |

**Linux:** make executable and move to PATH:

```sh
chmod +x llm-manager-linux-x86_64
sudo mv llm-manager-linux-x86_64 /usr/local/bin/llm-manager
```

**macOS:** make executable and remove quarantine:

```sh
chmod +x llm-manager-macos-arm64
xattr -d com.apple.quarantine llm-manager-macos-arm64
sudo mv llm-manager-macos-arm64 /usr/local/bin/llm-manager
```

**Windows:** rename to `llm-manager.exe` and place in any directory on your `PATH`, or install the `.msi` package which does this automatically.

### Build from source

```sh
cargo build --release
```

The binary is at `target/release/llm-manager` (or `target\release\llm-manager.exe` on Windows).

Linux requires these system libraries at build time:

```sh
sudo apt-get install -y \
  libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libxkbcommon-dev libssl-dev libwayland-dev libgl1-mesa-dev
```

### Package managers (Linux)

Build a `.deb` or `.rpm` from source with the appropriate `cargo` plugin:

```sh
cargo install cargo-deb && cargo deb          # → target/debian/*.deb
cargo install cargo-generate-rpm && cargo generate-rpm  # → target/generate-rpm/*.rpm
```

## Requirements

- [Ollama](https://ollama.com) running locally (`http://localhost:11434`)
- NVIDIA GPU with `nvidia-smi` in PATH, or AMD GPU with `rocm-smi`, for VRAM monitoring (optional — CPU-only operation is supported)

## Quick start

```sh
# Open the GUI (default when run with no arguments)
llm-manager

# Or run setup headlessly, then start the proxy
llm-manager setup
llm-manager start
```

On first launch the GUI detects whether the Python environment is ready and offers a one-click setup if not.

## API endpoint

Once the proxy is running, it listens at `http://localhost:4000/v1`. The API key is randomly generated on first run and shown in the GUI. Any OpenAI-compatible client (Continue.dev, Cline, VS Code extensions, curl) can point to this endpoint:

```sh
curl http://localhost:4000/v1/chat/completions \
  -H "Authorization: Bearer <your-api-key>" \
  -H "Content-Type: application/json" \
  -d '{"model": "deepseek-r1", "messages": [{"role": "user", "content": "Hello"}]}'
```

Find your API key in the GUI under the proxy controls bar, or run `llm-manager config show`.

## CLI reference

```text
llm-manager                 Open the GUI
llm-manager setup           Install Python environment and LiteLLM
llm-manager start           Start the LiteLLM proxy in the background
llm-manager start --follow  Start and stream logs to stdout
llm-manager stop            Stop the proxy
llm-manager restart         Restart the proxy
llm-manager status          Show process status
llm-manager logs            Tail the LiteLLM log file

llm-manager config show              Print current configuration
llm-manager config show --reveal     Print API key in full
llm-manager config init              Write default configuration
llm-manager config add-model         Add a model entry
llm-manager config remove-model      Remove a model entry
llm-manager config show-litellm      Print the generated litellm_config.yaml
llm-manager config list-mcp          List configured MCP servers
llm-manager config add-mcp-server    Register an MCP server
llm-manager config remove-mcp-server Remove an MCP server
```

## Configuration

The config file is stored at:

| Platform | Path |
| --- | --- |
| Linux | `~/.local/share/llm-manager/config.toml` |
| macOS | `~/Library/Application Support/llm-manager/config.toml` |
| Windows | `%APPDATA%\llm-manager\config.toml` |

Example:

```toml
[server]
host = "localhost"
port = 4000
api_key = "your-generated-key"
# database_url = "sqlite:///path/to/litellm.db"
# database_url = "postgresql://user:pass@localhost/litellm"

[[models]]
name = "deepseek-r1"
ollama_model = "deepseek-r1:8b"
ollama_base = "http://localhost:11434"
description = "Heavy debugging and reasoning specialist"

[[mcp_servers]]
name = "filesystem"
command = "/usr/local/bin/mcp-filesystem"
args = ["--root", "/home/user/projects"]
```

## Design and maintenance docs

Maintainer-focused design docs live in [docs/](docs/README.md). Start there for architecture, GUI threading, process I/O, config/YAML generation, provider integrations, observability, security, and release packaging notes.

## Versioning

This project follows [Semantic Versioning](https://semver.org):

- **MAJOR** — breaking changes to the CLI interface or `config.toml` format that require user action
- **MINOR** — new features; backwards-compatible with existing configs and scripts
- **PATCH** — bug fixes; no interface changes

Pre-1.0 versions (`0.x.y`) may have breaking MINOR changes as the interface stabilises.

## License

Apache 2.0 — see [LICENSE](LICENSE).
