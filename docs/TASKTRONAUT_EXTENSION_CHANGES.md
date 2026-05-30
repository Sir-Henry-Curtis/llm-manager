# Tasktronaut Extension Changes

This document captures the extension-side changes needed to keep normal chat
conversational while still supporting richer Tasktronaut workflow context when
the user explicitly asks for it.

## Problems Observed

Normal chat messages are receiving too much operational context, such as:

- Raw active-task JSON.
- IDE setup blocks with open tabs.
- Workflow UI labels such as `Checkpoint`, `Compare`, and `Restore`.
- Tool-call JSON such as `ask_followup_question` instead of plain assistant text.

This makes the model feel less conversational and can spend context on state the
user did not ask to use.

## Desired Behavior

For ordinary user messages, Tasktronaut should inject little or no extra context.
The assistant should receive only the user's request plus minimal IDE context if
it is genuinely useful.

For explicit workflow commands, such as `/gsd-next` or other `/gsd-*` commands,
Tasktronaut may inject richer planning state, roadmap excerpts, task status, and
phase plans.

## Required Extension Changes

### 1. Split Normal Chat From Workflow Mode

The extension should classify each turn before adding context.

Suggested rules:

- If the user prompt starts with or contains a recognized workflow command,
  enable workflow context injection.
- Otherwise, use conversational mode and avoid workflow/task dumps.

Example:

```ts
const isWorkflowCommand = /(^|\s)\/gsd-[a-zA-Z0-9-]+/.test(userPrompt);

if (isWorkflowCommand) {
  injectWorkflowContext();
} else {
  injectMinimalContext();
}
```

### 2. Make IDE Context Minimal And Optional

The current IDE block can still be useful, but it should be compact.

Prefer:

```text
Open file: ROADMAP.md
```

Avoid:

```text
Context from my IDE setup:
Open tabs:
- ROADMAP.md: ROADMAP.md
```

For normal chat, consider omitting open tabs entirely unless the user references
"this file", "the open tab", or similar.

### 3. Do Not Inject UI Labels Into Prompts

Labels such as `Checkpoint`, `Compare`, and `Restore` are UI controls. They
should not be sent to the model as task context.

If the model needs checkpoint state, send structured semantic state instead:

```json
{
  "workflow": "active",
  "current_task": "Analyze requirements and constraints"
}
```

Do not send rendered button labels.

### 4. Summarize Task State

For conversational mode, task state should be one short sentence at most.

Example:

```text
Tasktronaut workflow is active; detailed workflow context is available on request.
```

For workflow mode, include bounded context:

- Current phase.
- Current step.
- Current task summary.
- Relevant roadmap excerpt.
- Relevant plan excerpt.

Avoid injecting full raw state unless the command specifically requires it.

### 5. Render Tool Calls Instead Of Showing JSON

The extension is currently surfacing tool-call payloads such as:

```json
{
  "name": "ask_followup_question",
  "arguments": {
    "question": "How can I assist you today?",
    "task_progress": "Initial greeting and user introduction"
  }
}
```

That should be rendered as assistant text:

```text
How can I assist you today?
```

Suggested handling:

```ts
if (toolCall.name === "ask_followup_question") {
  showAssistantMessage(toolCall.arguments.question);
  return;
}
```

If the extension cannot execute/render `ask_followup_question`, it should not
expose that tool to the model in normal chat.

### 6. Add A Plain-Text Fallback Instruction

In the extension's normal-chat system prompt, add a guardrail:

```text
Ask follow-up questions in plain English. Do not print JSON tool calls or tool
payloads as assistant text.
```

This is not a substitute for proper tool-call handling, but it improves behavior
when the model has no usable tool execution path.

### 7. Keep Full Context Opt-In

Recommended user-facing controls:

- `Use workflow context` toggle.
- `Attach current task` button.
- `Attach roadmap excerpt` button.
- `/gsd-*` command path for automatic full workflow context.

Normal chat should remain lightweight by default.

## Local Hook Change Already Made

The local `.tasktronautrules/hooks/TaskStart.js` hook was changed to stop
injecting full GSD state at every task start. It now emits only a short hint.

That helps with GSD hook noise, but it does not fix extension-generated IDE
context or leaked tool-call JSON. Those require extension changes.

## Acceptance Criteria

- A normal greeting receives a normal assistant greeting, not JSON.
- Normal chat does not include raw task JSON, checkpoint UI labels, or roadmap
  dumps.
- `/gsd-*` commands still receive enough workflow context to operate correctly.
- `ask_followup_question` is either rendered as plain assistant text or not
  exposed in normal chat.
- The user can opt into richer Tasktronaut context when needed.
