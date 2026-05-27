# Process and Console I/O

## Reader and Goal

This doc is for maintainers changing setup, repair, LiteLLM lifecycle, or any command execution path. After reading it, you should be able to add a subprocess without opening surprise terminals, losing output, or hanging on stdin.

## Process Categories

llm-manager runs several kinds of external processes:

| Category | Examples | Lifetime |
| --- | --- | --- |
| Managed service | LiteLLM proxy | Long-lived, tracked by PID file |
| Setup and repair commands | uv, venv creation, pip install, Prisma generation | Short-lived, output streamed |
| Component probes | version checks, command availability checks | Short-lived, usually silent |
| Platform helpers | process listing, process termination, package installers | Short-lived, platform-specific |

Each category has different I/O expectations. Do not apply the same stdio policy blindly to all of them.

## GUI Mode Policy

In GUI mode, user-visible subprocesses should stream output to the embedded console. This includes setup, repair, and any install or download command that might take more than a moment.

For these subprocesses:

- pipe stdout;
- pipe stderr;
- pipe stdin;
- forward output lines to the console;
- expose stdin through the console input bar;
- clear stdin when the child exits;
- never use a modal prompt for subprocess input.

The user should be able to see what the process is doing and respond inline if the process asks for input.

## CLI Mode Policy

CLI commands may use terminal conventions.

When the user asks to follow logs, inheriting stdout and stderr is acceptable because the user intentionally ran a terminal command.

When the user starts LiteLLM without following logs, stdout and stderr should go to the LiteLLM log file so the service can keep running after the CLI command returns.

CLI output should report:

- what process was started or stopped;
- the PID when available;
- the endpoint when available;
- the log file location for troubleshooting;
- whether health checks passed.

## Silent Probes

Silent probes are allowed when they are quick, noninteractive, and not part of a visible setup or repair workflow. Examples include checking a version string or seeing whether a command exists.

If a probe may hang, download, install, prompt, or take noticeable time, treat it as user-visible work and stream it to the console.

## LiteLLM Lifecycle

Starting LiteLLM follows this sequence:

1. Check for an existing PID.
2. If the PID is alive, report that the proxy is already running.
3. If the PID is stale, remove the stale PID file.
4. Regenerate the LiteLLM YAML from app config.
5. If a database URL is configured, apply the Prisma schema.
6. Spawn the LiteLLM binary from the managed Python environment.
7. Write the child PID.
8. In non-follow mode, wait briefly and run a health check.

Stopping LiteLLM follows this sequence:

1. Read the PID file.
2. If no PID exists, report stopped.
3. If the PID is stale, remove the PID file.
4. If the PID is alive, terminate it with the platform-specific mechanism.
5. Remove the PID file.

Restart is stop, a short pause, then start.

## PID and Health Are Different

PID-alive means the process exists. API-healthy means the HTTP endpoint responds as expected. Treat them as separate signals.

A process can be alive while still starting, misconfigured, blocked on database setup, or listening on a different interface. UI should show both process state and API health when possible.

## Console Stdin

The console input bar sends complete lines to the active subprocess. It should be enabled only while a subprocess stdin sender is present.

Only one active stdin target is supported. If future work needs multiple interactive subprocesses, introduce an explicit process identity and route input by identity instead of sharing one sender.

## Logging Surfaces

There are two distinct logs:

| Log | Purpose |
| --- | --- |
| LiteLLM log | Proxy stdout/stderr, request traces, provider failures, admin UI errors. |
| App log | llm-manager diagnostics, startup events, internal failures. |

The embedded console displays recent and live LiteLLM log lines plus setup and repair output. It is a user-facing operational console, not a complete archival log.

## Cross-Platform Notes

Windows GUI builds should not open a console host during normal GUI operation. Child processes should not inherit console handles in GUI workflows.

Process liveness and termination are platform-specific. Keep those details behind process helpers so the GUI and CLI do not need conditional logic.

Shell-specific behavior should be avoided where possible. Prefer direct `Command` invocation with explicit args. Use a shell only when the platform installer requires it.

## Adding a New Subprocess

Use this checklist:

1. Decide whether the subprocess is GUI-visible, CLI-visible, or a silent probe.
2. For GUI-visible work, route through the logged spawn helper.
3. Pass args as structured arguments, not a shell string.
4. Set environment variables explicitly.
5. Stream stdout and stderr line-by-line.
6. Make stdin available only if the child could need it.
7. Clear stdin on exit.
8. Report non-zero exit codes with the command context.
9. Add tests around command construction or pure path selection where possible.

## Common Failure Modes

A hidden hang usually means the child expects stdin but no stdin pipe is connected.

Missing console output usually means a code path used a raw `Command` instead of the logged helper.

A stale "running" state usually means the PID file was not removed after process exit or failed termination.

A service that starts but fails health usually points to generated config, database setup, port binding, or missing LiteLLM dependencies.
