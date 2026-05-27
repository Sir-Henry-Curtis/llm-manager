# Provider Integrations

## Reader and Goal

This doc is for maintainers changing Ollama, HuggingFace, registry browsing, model downloads, VRAM estimates, or future runtime support. After reading it, you should be able to modify a provider integration without breaking model management or confusing provider boundaries.

## Provider Layers

llm-manager currently has one runtime provider and two discovery sources.

| Layer | Role |
| --- | --- |
| Ollama local API | Runtime for local inference, local model storage, pulls, deletes, unloads, loaded-model status. |
| Ollama registry | Discovery and freshness data for Ollama-native model families and tags. |
| HuggingFace Hub | Discovery for GGUF models that Ollama can pull through `hf.co/...` references. |

LiteLLM is the OpenAI-compatible proxy, not the model runtime. It forwards requests to Ollama.

## HTTP Client Policy

Provider calls use blocking HTTP with explicit timeouts. There is no async runtime.

Short status checks should have short timeouts. Downloads and pulls may need much longer timeouts and streaming handling.

Provider functions should return structured data from the integration boundary. UI code should not parse provider-specific JSON or HTML directly.

## Ollama Local API

The local Ollama API is used for:

| Operation | Purpose |
| --- | --- |
| List local tags | Determine which configured models are downloaded, their disk size, and local digest. |
| List running models | Estimate active VRAM use by model. |
| Pull model | Download models with streaming progress. |
| Delete model | Remove local model storage. |
| Generate with `keep_alive: 0` | Force-unload a model from VRAM. |

Model pull progress arrives as newline-delimited JSON. The pull loop should check cancellation between chunks.

Loaded-model VRAM is reported by Ollama in bytes and converted for display.

## Ollama Registry

Registry discovery uses multiple sources:

| Source | Purpose |
| --- | --- |
| Ollama search page | Find model families by keyword. |
| Ollama tags page | Find canonical size tags. |
| Ollama model page | Fetch short descriptions. |
| Ollama tags API | Fetch popular/trending models. |
| Registry manifest HEAD | Check whether a model/tag exists and whether a local digest is stale. |

Some Ollama pages are HTML and can change without notice. Keep scraping logic isolated, covered by tests where possible, and prepared to return partial data.

The manifest HEAD check is more authoritative than tags-page scraping for availability. Use it when the tags page returns nothing or when checking for updates.

## HuggingFace Hub

HuggingFace discovery uses JSON APIs and should not scrape HTML.

The integration searches for GGUF models, lists GGUF files in a repository, extracts quantization labels from filenames, and sorts file variants by size.

Downloaded HuggingFace models are still represented as Ollama model references. A model like `hf.co/user/repo:Q4_K_M` is passed to Ollama, and everything downstream treats it like any other Ollama model.

## VRAM Estimates

VRAM estimates are heuristics used for filtering and warnings. They are not guarantees.

Ollama-native tags are estimated from parameter count in the tag. The current heuristic is roughly 0.6 GB per billion parameters, aimed at common 4-bit quantized models.

HuggingFace GGUF variants are estimated from file size. This is usually closer than parameter-count estimates because the quantized artifact size is known.

When a size is unknown:

- search results can show the model with less certainty;
- popular lists may filter more aggressively to avoid noise;
- UI should make uncertainty visible rather than pretending the model is safe.

## Digest and Update Checks

Local model entries may include a digest from Ollama. Registry manifest HEAD responses may include a remote digest.

If both exist and differ, the UI can mark an update as available. HuggingFace-backed references are currently skipped by this native Ollama digest check.

Digest checks should be lightweight and should not block drawing. Spawn them as background work after local model state is known.

## Error Handling

Use `Result` when an operation was explicitly requested by the user and failure should be surfaced. Examples: pull, delete, unload, search.

Use `Option` when a network check has a meaningful unknown state. Example: registry availability can be available, unavailable, or transiently unknown.

Avoid collapsing "not found" and "network failed" into the same state unless the UI copy makes that ambiguity clear.

## Testability

Provider functions that hit fixed production URLs should have internal variants that accept a base URL. Tests can point those variants at a mock HTTP server.

Keep parsing helpers pure where possible. Pure helpers are the easiest place to cover:

- VRAM estimate boundaries;
- quant label extraction;
- download count formatting;
- digest header parsing;
- log-independent provider data parsing.

## Adding a New Runtime Provider

A future runtime such as llama.cpp server or vLLM should not be squeezed into Ollama-specific names.

Before adding another runtime, define:

1. How models are discovered.
2. How models are downloaded or located.
3. How running/loaded models are detected.
4. How VRAM or memory usage is estimated.
5. How LiteLLM YAML names the provider.
6. How health is checked.
7. How logs and errors are surfaced.
8. Whether the runtime is managed by llm-manager or only referenced.

If those answers differ materially from Ollama, introduce a runtime abstraction rather than growing Ollama conditionals throughout the GUI.
