# Config and LiteLLM YAML

## Reader and Goal

This doc is for maintainers changing user config, generated LiteLLM config, model entries, MCP server entries, or config migrations. After reading it, you should be able to add a config field without breaking existing installs or producing invalid LiteLLM YAML.

## Source of Truth

The app config is the source of truth. LiteLLM YAML is generated output.

Users may edit the app config. They should not need to edit generated YAML for normal operation. Regenerate the YAML whenever the proxy starts or restarts.

## Config Shape

The top-level config has three sections:

```toml
[server]
host = "localhost"
port = 4000
api_key = "generated-secret"
database_url = "sqlite:///optional/path/to/litellm.db"

[[models]]
name = "qwen3-coder"
ollama_model = "qwen3-coder:30b"
ollama_base = "http://localhost:11434"
description = "Primary Rust coding assistant"
size_hint = "19 GB"

[[mcp_servers]]
name = "filesystem"
command = "/usr/local/bin/mcp-filesystem"
args = ["--root", "/home/user/projects"]
```

The server section controls the LiteLLM listener and admin/database integration.

Each model entry maps one user-facing model name to one Ollama model tag or one HuggingFace-backed Ollama reference.

Each MCP server entry is copied into the generated LiteLLM MCP server map.

## Defaults and Backfill

New configs are created with a default server and a small set of starter models.

The API key is generated on first run. It should be stable after generation. If an older config has an empty API key, loading the config generates and persists a replacement.

Model `size_hint` is UI metadata. It may be backfilled from built-in defaults when missing. It is not used to determine whether a model is actually installed.

Use Serde defaults for new optional fields so old configs continue to load.

## Server Fields

| Field | Meaning | Compatibility notes |
| --- | --- | --- |
| `host` | Interface LiteLLM binds to. | Default should stay local unless the user opts into LAN exposure. |
| `port` | LiteLLM listen port. | Changing it affects client endpoint URLs. |
| `api_key` | LiteLLM master key and bearer token. | Treat as a secret. Generate when absent. |
| `database_url` | Optional LiteLLM database URL. | Enables admin UI features. SQLite and PostgreSQL have different capabilities. |

The effective database URL is currently the configured value. If it is absent, LiteLLM runs without the database-backed admin features.

## Model Mapping

For each configured model, generated YAML contains:

```yaml
model_name: qwen3-coder
litellm_params:
  model: ollama/qwen3-coder:30b
  api_base: http://localhost:11434
```

The generated LiteLLM model string always uses the `ollama/` provider prefix because Ollama is the runtime. HuggingFace GGUF models are still routed through Ollama by using Ollama's `hf.co/...` model reference.

The user-facing `name` is what OpenAI-compatible clients send in the `model` field. It does not need to match the underlying Ollama tag.

## MCP Mapping

An MCP server should use either an HTTP/SSE URL or a stdio command.

HTTP-style entry:

```toml
[[mcp_servers]]
name = "browser"
url = "http://localhost:8080/mcp"
```

stdio-style entry:

```toml
[[mcp_servers]]
name = "filesystem"
command = "/usr/local/bin/mcp-filesystem"
args = ["--root", "/home/user/projects"]
```

Generated YAML preserves the server name as the map key and includes URL, command, args, and env values when present.

Validation should enforce:

- names are unique;
- an entry has exactly one transport;
- commands are not empty;
- URLs are not empty;
- environment values are intentional because they may contain secrets.

## Database URL Behavior

SQLite is useful for local admin UI and usage stats. PostgreSQL is required for some advanced LiteLLM features such as production-grade virtual key workflows.

Database setup can require Prisma client generation and schema push. Those operations belong to setup, repair, or process-start paths, not to pure config serialization.

Do not silently invent a database URL unless the product decision says a local database is the default. A commented example in docs is different from an active config value.

## Generated YAML Rules

Generated YAML should include:

- `model_list`;
- `general_settings.master_key`;
- `general_settings.database_url` only when configured;
- `mcp_servers` only when at least one MCP server is configured.

Do not serialize empty optional sections just to make the output look complete. Keeping generated YAML small makes it easier to inspect.

## Migration Policy

Before 1.0, minor releases may still introduce breaking config changes, but avoid them unless there is a strong reason.

For additive changes:

1. Add a Serde default.
2. Keep old config loading.
3. Backfill only when the missing value can be derived safely.
4. Save the migrated config only when persistence is intentional.
5. Add a round-trip test.

For breaking changes:

1. Document the old and new shape.
2. Provide a best-effort migration.
3. Preserve secrets.
4. Make failure messages name the field the user must fix.
5. Update the versioning notes and release notes.

## Adding a Config Field

Use this checklist:

1. Decide whether the field is persisted config or transient GUI state.
2. Add the field with a default.
3. Add it to config examples if users should edit it.
4. Add generated YAML behavior if LiteLLM needs it.
5. Add CLI and GUI controls if it is user-facing.
6. Add load/save round-trip coverage.
7. Add YAML generation coverage if applicable.
8. Consider whether it is sensitive and should be masked in UI output.
