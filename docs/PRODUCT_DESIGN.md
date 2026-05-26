# Product Design — llm-manager

## Problem statement

Running local language models as development infrastructure — not as a toy chat interface, but as a stable API endpoint that IDE extensions, agents, and scripts can rely on — requires assembling several moving parts by hand:

1. Install and maintain Ollama
2. Choose and download the right model sizes for your GPU
3. Configure LiteLLM with a YAML file that maps model names to Ollama backends
4. Create and maintain a Python virtual environment for LiteLLM
5. Manage the LiteLLM process (start on boot, restart after config changes, watch logs)
6. Monitor VRAM to know whether a model is loaded and what headroom remains
7. Optionally configure MCP servers for agentic clients

None of these steps is individually difficult, but together they form a maintenance surface that is entirely manual, CLI-only, and opaque to anyone who doesn't already know what LiteLLM is and how it interacts with Ollama.

## Solution

llm-manager is a native desktop application that owns this entire stack. It presents a single GUI control panel covering model management, proxy lifecycle, VRAM monitoring, and MCP configuration — while remaining fully operable from the CLI for scripting and automation.

The core value proposition is: **download a single binary, run it, and everything from model selection to API availability is managed in one place.**

## Target users

### Primary: developer using local models as coding infrastructure

- Runs one or more IDE extensions (Cline, Continue.dev, VS Code Copilot alternatives) that need an OpenAI-compatible endpoint
- Has a GPU with 6–24 GB VRAM; selects model sizes accordingly
- Wants to switch between models without editing YAML or restarting services manually
- Comfortable with the terminal but values not having to be there for routine tasks

### Secondary: AI developer/researcher

- Runs local models for evaluation, fine-tuning prep, or prompt engineering
- Needs a stable, scriptable API — uses the CLI interface more than the GUI
- May run multiple Ollama instances or connect to remote machines

### Not the primary target

- Users who primarily want a chat interface (Open WebUI, Jan.ai, LM Studio serve this better)
- Enterprise teams needing multi-user auth, SSO, or audit logging at scale (LiteLLM's own hosted offering serves this)

## Market positioning

| Tool | What it is | What it isn't |
|---|---|---|
| **LM Studio** | Full desktop app with its own inference engine and API server | A proxy manager; uses its own engine, not Ollama |
| **Open WebUI** | Web-based chat UI for Ollama | A management or proxy layer |
| **Jan.ai** | Chat-first desktop app | A proxy or infrastructure tool |
| **Ollama CLI** | The model runner itself | Has any GUI |
| **LiteLLM (raw)** | OpenAI-compatible proxy supporting dozens of backends | Has any GUI; requires manual config and Python knowledge |
| **llm-manager** | Native GUI for managing LiteLLM + Ollama together | A chat interface |

The gap llm-manager fills is the **management layer between Ollama and the rest of the developer's toolchain**. No existing tool manages this handoff with a native GUI.

## Key design decisions

### Native binary, not Electron or web

A machine running a 14B parameter model at full VRAM capacity cannot afford the overhead of a web browser or an Electron app for its management interface. The Rust + egui stack produces a binary that starts in under 100ms and uses negligible CPU and RAM at idle.

### LiteLLM as the proxy, not a custom one

LiteLLM is already the de facto standard for OpenAI-compatible local model proxies. It has active maintenance, broad backend support, and is understood by the ecosystem of tools that consume it. Building a custom proxy would duplicate this work without improving the user's experience.

### Ollama as the model runner

Ollama handles the hard parts of local inference: GGUF quantization, GPU offloading, model caching, and per-request context management. It is the dominant runtime for consumer GPU inference as of 2025. Supporting alternative runtimes (llama.cpp server, vLLM) is on the roadmap but not in scope for v0.1.

### Config as TOML, generated LiteLLM YAML

The user-facing config is TOML (human-readable, forgiving). The LiteLLM config is generated from it at startup, keeping the user entirely out of YAML editing for routine operations. Advanced users can still inspect the generated YAML via `llm-manager config show-litellm`.

### GPU-aware model browsing

The model browser filters popular and search results to only show models whose VRAM estimate fits the user's detected GPU. This is the critical UX insight: showing a user with 8 GB VRAM a 600 GB model is noise, not signal. The filter is aggressive by design — unknown-size models are hidden in the popular section rather than shown with a warning.

## MCP as a differentiator

The Model Context Protocol (MCP) is the emerging standard for tool use in agentic AI clients (Claude Code, Cline, Continue.dev). llm-manager manages MCP server configuration alongside the LLM proxy configuration — something no other tool currently does. This positions it at the intersection of the two key infrastructure components that agentic developers need.

As the MCP ecosystem grows (more servers, more clients), the value of managing them alongside the model endpoint in one place increases.

## Licensing strategy

Apache 2.0. Reasoning:

- All dependencies are MIT, Apache 2.0, or weak copyleft (MPL-2.0 for `colored` — only applies to modifications of that library, not to this project)
- Apache 2.0 adds an explicit patent grant, which is relevant given the novelty of the MCP + LiteLLM + Ollama integration
- Permissive licensing encourages ecosystem adoption without preventing future commercial offerings
- Compatible with all dependency licenses in the tree

## Naming research

See [Jackshaft Naming Research](JACKSHAFT_NAMING_RESEARCH.md) for the current rationale, quick collision screen, and follow-up clearance steps for the leading rename candidate.
