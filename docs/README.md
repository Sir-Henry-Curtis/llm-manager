# Maintainer Docs

These docs describe the design decisions and maintenance rules behind llm-manager. They are intended for contributors and future maintainers, not end-user quick start material.

Start here:

- [Architecture](ARCHITECTURE.md) - high-level module map and data flow.
- [Product Design](PRODUCT_DESIGN.md) - audience, positioning, and product choices.
- [GUI State and Threading](GUI_STATE_AND_THREADING.md) - how UI state, background threads, deferred actions, and repainting work.
- [Process and Console I/O](PROCESS_AND_CONSOLE_IO.md) - subprocess lifecycle, embedded console rules, PID files, and stdio policy.
- [Config and LiteLLM YAML](CONFIG_AND_LITELLM_YAML.md) - app config schema, generated YAML, MCP mapping, database URL behavior, and migrations.
- [Provider Integrations](PROVIDER_INTEGRATIONS.md) - Ollama, Ollama registry, HuggingFace GGUF discovery, VRAM estimates, and future runtimes.
- [Observability and Stats](OBSERVABILITY_AND_STATS.md) - logs, health checks, stats database, log parsing, and error banners.
- [Security Model](SECURITY_MODEL.md) - trust boundaries for API keys, network binding, MCP commands, downloads, and logs.
- [Release and Packaging](RELEASE_AND_PACKAGING.md) - versioning, artifacts, package metadata, and release checklist.

If you add a subsystem with non-obvious invariants, add a short maintainer doc here and link it from this index.
