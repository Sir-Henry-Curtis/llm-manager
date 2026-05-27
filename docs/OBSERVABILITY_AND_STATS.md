# Observability and Stats

## Reader and Goal

This doc is for maintainers changing logs, health checks, request stats, error banners, or diagnostic UI. After reading it, you should be able to add an observable signal and know where it should appear.

## Observability Surfaces

llm-manager has several diagnostic surfaces:

| Surface | Audience | Purpose |
| --- | --- | --- |
| Embedded console | End user | Live operational output from setup, repair, and LiteLLM logs. |
| LiteLLM log file | User and maintainer | Persistent proxy stdout/stderr and request traces. |
| App log file | Maintainer | llm-manager internal diagnostics. |
| SQLite stats DB | GUI | Per-model request counts, tokens, latency percentiles, sparkline data. |
| Health indicators | End user | Proxy process, API, admin UI, Ollama availability. |
| Error banners | End user | Known actionable provider failures such as CUDA or OOM problems. |

The goal is not to log everything. The goal is to make failure states explain themselves from inside the app whenever possible.

## Data Flow

The main request-observability flow is:

1. LiteLLM writes stdout/stderr.
2. llm-manager stores those lines in the LiteLLM log file.
3. A background tailer reads new lines.
4. Lines are appended to the embedded console.
5. Known error patterns may set an error banner.
6. Request-stat lines are parsed into records.
7. Records are written to SQLite.
8. Aggregated stats are copied into GUI state.
9. Model cards render request count, token totals, latency percentiles, and sparkline.

This flow is eventually consistent. It is okay for the UI to lag a log line by a poll interval.

## Embedded Console

The console is the user's live operations pane. It should contain:

- setup and repair output;
- LiteLLM recent and live log lines;
- component check summaries;
- visible errors from user-triggered operations.

It should not become a dumping ground for high-volume internal debug logs. Those belong in the app log.

The console has bounded history. If an issue needs durable retention, write it to a file-backed log as well.

## App Log

The app log is for llm-manager's own diagnostics: startup, internal errors, unexpected state transitions, and maintainer-oriented details that would be noisy in the console.

Use structured logging macros for new app diagnostics. Do not use the app log to store user secrets, database URLs with credentials, full API keys, or arbitrary MCP environment variables.

## Stats DB

The stats database stores request records with:

- model name;
- timestamp;
- input token count;
- output token count;
- latency in milliseconds.

Aggregates are computed when stats are requested:

- total request count;
- total input tokens;
- total output tokens;
- p50 latency;
- p95 latency;
- last 50 latency values for the sparkline.

The percentile method is nearest-rank over sorted latencies. It is simple and stable enough for local UI diagnostics.

## Log Parsing

The parser tries three strategies:

1. Parse a whole line as JSON.
2. Parse JSON embedded inside a larger line.
3. Parse known text patterns.

The parser strips the `ollama/` prefix from model names so records match configured model names more naturally.

Parsing should be tolerant. A non-matching line is not an error; it just does not produce a request record.

When LiteLLM changes log formats, prefer adding a parser test with a real sample line before changing parsing logic.

## Error Banners

Error banners are for recognizable, actionable failures. Current examples include CUDA initialization problems, GPU out-of-memory events, and version mismatches.

Only promote an error to a banner when:

- the pattern is specific enough to avoid false positives;
- the message suggests a user action or likely cause;
- repeating the banner will not make the app unusable.

Dismissal should hide the current banner, not erase the underlying log line.

## Health Checks

The GUI tracks several health signals:

| Signal | Meaning |
| --- | --- |
| PID alive | The LiteLLM process exists. |
| API health | The LiteLLM API endpoint responds. |
| Admin UI health | The `/ui` route responds while the proxy is running. |
| Ollama online | The configured Ollama API responds. |
| Component health | uv, Python environment, LiteLLM, and Ollama installation status. |

These signals should remain separate. Combining them into one "ready" boolean hides useful diagnostic information.

## Adding a New Signal

Use this checklist:

1. Decide the audience: user, maintainer, or both.
2. Decide the surface: console, app log, stats DB, model card, banner, or health indicator.
3. Keep high-volume data out of `GuiState`.
4. Store durable data in a file or database if it matters after restart.
5. Redact secrets before logging.
6. Add parser or aggregation tests for nontrivial extraction.
7. Make UI copy actionable, not just technical.

## Troubleshooting Guide

If the proxy is running but the API is unhealthy, inspect generated config, port binding, database setup, and LiteLLM startup output.

If stats are empty but requests are flowing, inspect LiteLLM log format and parser coverage.

If the console is empty during setup, the command probably bypassed the logged subprocess helper.

If app logs are empty, check that file logging initialized before the event and that the environment log filter is not too restrictive.
