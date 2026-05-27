# GUI State and Threading

## Reader and Goal

This doc is for maintainers changing the GUI, adding background work, or moving code between GUI modules. After reading it, you should be able to add a new UI-driven operation without blocking the egui thread, deadlocking `GuiState`, or leaving stale UI behind.

## Mental Model

The GUI is an immediate-mode egui app. Every frame redraws from current state. Long-running work happens on plain background threads, not an async runtime.

There are three important buckets of state:

| State | Purpose |
| --- | --- |
| `LLMManagerApp` fields | Long-lived app ownership: loaded config, modal state, form buffers, one-shot "started" flags. |
| `GuiState` | Observable state shared with background threads: model status, health, queue state, console lines, stats, search results. |
| `AppConfig` | The persisted user configuration and the source of truth for generated LiteLLM YAML. |

`GuiState` is wrapped in `Arc<Mutex<_>>` because background threads need to publish results to the UI. `AppConfig` is owned by the app and should be mutated on the UI thread through `&mut self` methods.

## Ownership Rules

Use `AppConfig` when the value must persist to disk or affect generated LiteLLM config. Examples: model entries, MCP servers, server host/port, database URL, API key.

Use `GuiState` when the value is transient UI or observed runtime state. Examples: "Ollama is online", pull progress, search busy flags, current GPU information, loaded models, active console lines.

If a value starts as config and becomes visible runtime state, copy it into `GuiState` during app initialization. Do not treat that copy as authoritative unless the UI action explicitly writes back to `AppConfig` and saves it.

## Locking Rules

Keep `GuiState` locks short. A good lock does one of these:

- reads a few fields into local variables before drawing;
- writes a completed background result;
- takes a pending action and clears it;
- appends a line to the console.

Do not hold the mutex while doing network I/O, filesystem I/O, process spawning, sleeping, parsing large responses, or calling code that might call back into UI state.

The normal pattern is:

1. Lock `GuiState`.
2. Clone the inputs needed by the operation.
3. Drop the lock.
4. Do the slow work.
5. Lock `GuiState` again only to publish the result.
6. Drop the lock.
7. Request repaint.

Request repaint after publishing a result. Prefer dropping the lock before calling `request_repaint()` so the next frame does not contend with the writer.

## Deferred Actions

egui draw methods often run in contexts where mutating the whole app is awkward or unsafe. For actions that need `&mut self`, draw code should set a `pending_*` field in `GuiState`. The app's update loop then takes and handles the pending action outside the draw closure.

Use deferred actions for operations that mutate `AppConfig`, start or stop processes, remove models, add MCP servers, or open modals.

Do not use deferred actions for local rendering state that can live directly on `LLMManagerApp`, such as text fields, selected tabs, reveal toggles, or modal visibility.

## Background Thread Types

The app currently uses these categories of background work:

| Thread type | Trigger | Writes back |
| --- | --- | --- |
| Status polling | app startup | process health, API health, Ollama status, local models, loaded models, GPU and CPU usage |
| Component check | app startup or user request | install health and console lines |
| LiteLLM log tail | app startup | console lines, stats, known error banners |
| Registry fetch | startup or search | Ollama registry cards, tags, descriptions, availability |
| HuggingFace fetch | startup or search | GGUF model cards and file variants |
| Pull/delete operations | user action | per-model status, queue state, cancellation state |
| Setup/repair | user action | console lines, setup state, install health |

Threads are detached. If a new operation needs structured cancellation, store an `Arc<AtomicBool>` or another explicit cancellation handle in `GuiState` and make the worker check it between chunks of work.

## Pull Queue Rules

Only one model pull runs at a time. The active pull is represented separately from the queue. When a pull finishes, it clears the active state, pops the next queued request, and starts another pull thread.

Cancellation should affect the active pull only. A queued item can be removed before it starts. A cancelled active pull should leave the model in a non-downloaded state rather than pretending it succeeded.

## Console Rules

The embedded console is shared by setup output, repair output, and LiteLLM log tailing. Background code should append complete lines, not partial fragments.

When a subprocess needs stdin, the GUI stores a sender for the current process. The console input bar sends complete lines through that sender. Clear the sender when the subprocess exits so the input bar disables itself.

## Adding a New UI Operation

Use this checklist:

1. Decide whether the resulting state is persisted config, transient runtime state, or both.
2. If draw code cannot safely mutate the app directly, add a narrow `pending_*` field.
3. In the update loop, take the pending action and start any slow work on a thread.
4. Clone only the inputs needed by the thread.
5. Publish progress in short `GuiState` locks.
6. Request repaint after progress or completion.
7. Save `AppConfig` only on the UI-side mutation path.
8. Add tests around pure helpers or state transitions where possible.

## GUI Module Split

The GUI is being split into smaller modules. Keep the split boring:

- state types and app construction stay in the GUI root module;
- background launchers stay together;
- actions that mutate config or start operations stay together;
- rendering-only sections live in small UI modules;
- UI modules should call app methods instead of duplicating business logic.

Rust only allows one canonical module source for `mod gui`. During the split, make sure the project does not keep two competing GUI roots. If both a flat GUI file and a directory module exist, choose one root and remove or rename the other before expecting builds to pass.

## Common Failure Modes

Deadlock usually means a lock was held while a callback, network call, or UI method tried to lock the same state.

Stale UI usually means a background thread published a result but did not request repaint.

Lost config usually means a GUI state copy was changed without mutating and saving `AppConfig`.

Janky rendering usually means slow work happened in an egui draw method or while holding the state lock.
