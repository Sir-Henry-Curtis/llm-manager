# Security Model

## Reader and Goal

This doc is for maintainers changing auth, networking, setup, MCP configuration, downloads, database behavior, or subprocess execution. After reading it, you should be able to identify the trust boundary a change crosses and apply the right safeguards.

## Security Posture

llm-manager is a local developer tool. It is not an enterprise multi-user control plane.

The default posture should be:

- bind locally unless the user opts into wider access;
- generate secrets instead of shipping defaults;
- make subprocess execution visible;
- avoid hiding network downloads;
- preserve user control over MCP commands;
- avoid logging secrets.

## Trust Boundaries

| Boundary | Risk |
| --- | --- |
| Local HTTP proxy | Other local or LAN clients may call the OpenAI-compatible API if they know the endpoint and key. |
| API key | Grants access to the LiteLLM proxy and may be accepted by the admin UI. |
| Database URL | May contain credentials and controls admin UI capabilities. |
| MCP stdio commands | Execute arbitrary local programs with the user's privileges. |
| MCP HTTP/SSE URLs | Connect LiteLLM to external tools or services. |
| Downloaded setup artifacts | uv and installers are fetched from the network. |
| Provider APIs | Ollama registry and HuggingFace metadata are external inputs. |
| Generated YAML | Feeds LiteLLM process behavior and may include secrets. |

## Authentication

Fresh installs generate an API key. Do not reintroduce a fixed default key.

The key should be masked in normal UI and CLI output. Revealing or copying the key should be an explicit user action.

Rotating the key changes the LiteLLM master key. If the proxy is running, restart or reload behavior must be clear so clients do not keep using a stale key.

## Network Binding

The default host should be local. Binding to all interfaces is a user choice and should be treated as exposing the proxy to the local network.

If the UI allows LAN binding, it should communicate that:

- the API key becomes important;
- any client on the reachable network may attempt requests;
- firewall and OS network settings matter.

## MCP Execution

stdio MCP servers are local command execution. llm-manager should not pretend they are safe just because they are config entries.

For stdio MCP entries:

- show the command and args clearly;
- preserve environment variables only when the user set them intentionally;
- avoid executing a command just to validate it unless the user requested validation;
- never add hidden arguments that expand the command's access.

HTTP/SSE MCP servers shift risk to a network service. Treat the URL as user-controlled and do not assume it is local.

## Downloads and Installers

Setup downloads uv and may invoke platform-specific installers for Ollama.

Download behavior should be visible in the console. If checksum or signature verification is added, document the source of truth and fail closed when verification fails.

Do not silently run new installers from setup or repair paths without making them visible to the user.

## Database URL

Database URLs often contain usernames, passwords, hostnames, and database names. Treat them as sensitive.

Avoid logging full database URLs. If diagnostic output needs to identify the database kind, log only the scheme or a redacted form.

SQLite paths are less sensitive than PostgreSQL credentials, but they may still reveal usernames or project names.

## Logs and Redaction

Do not log:

- full API keys;
- database passwords;
- complete Authorization headers;
- MCP environment variable values unless explicitly intended;
- full request bodies that may contain user prompts or proprietary code.

It is acceptable to log:

- model names;
- high-level operation names;
- non-secret endpoint host and port;
- exit statuses;
- redacted or truncated identifiers.

## External Metadata

Ollama registry pages and HuggingFace model metadata are external inputs. Treat descriptions, names, filenames, and tags as untrusted display strings.

Do not execute provider metadata. Do not use provider-provided names as filesystem paths without sanitization.

## Threat Scenarios

| Scenario | Mitigation |
| --- | --- |
| User exposes proxy on LAN with a weak or known key | Generate strong keys, mask by default, make binding explicit. |
| MCP command runs unexpected local code | Show command plainly, require user configuration, avoid hidden execution. |
| Database password appears in logs | Redact database URLs and environment values. |
| Setup command hangs on a hidden prompt | Route visible setup commands through the embedded console with stdin. |
| Registry metadata changes shape | Keep parsing isolated, tolerate failures, avoid trusting external text. |
| Generated YAML omits the master key | Test YAML generation and health check startup. |

## Security Checklist for Changes

Before merging a change that crosses a trust boundary:

1. Identify what new input is trusted.
2. Identify what secrets might be present.
3. Decide whether the user must opt in.
4. Make long-running or privileged subprocesses visible.
5. Redact secrets in console, app logs, and errors.
6. Add tests for generated config or auth behavior.
7. Update this doc if the boundary changes.
