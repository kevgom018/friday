# 0003. One provider trait, two adapters, neutral messages with opaque passthrough

- **Status**: Accepted
- **Date**: 2026-12-21
- **Requirements**: FR-50, NFR-9

## Context

Friday must work with Gemini, Claude, Ollama, vLLM and OpenAI-style APIs, chosen by the
user. Most of these speak the OpenAI chat-completions API; Claude has its own API and
an official Rust SDK. Providers attach data the client must send back unchanged:
Claude's thinking blocks, Gemini's thought signatures on tool calls. Losing them breaks
multi-step tool use. Conversations are stored, so one may continue on a different
provider than the one that started it.

## Decision

- A `Provider` trait with one method, `chat(ChatRequest) -> ChatResponse`.
- Two adapters: `claude.rs` (official `anthropic` SDK, beta Messages endpoint with
  server-side refusal fallbacks) and `openai_compat.rs` (`/chat/completions`, covering
  Gemini, Ollama, vLLM, OpenAI and others).
- Provider-neutral message types shaped like the Claude Messages API: text, tool use,
  tool result, plus `ContentBlock::Opaque(json)` for anything else, kept verbatim.
- Each adapter sends back its own opaque blocks and drops other providers' ones.

## Consequences

- Adding an OpenAI-compatible server is configuration only.
- Provider quirks stay inside adapters (Gemini's `extra_content`, Claude's refusal
  fallbacks, qwen3's `reasoning_effort`).
- Stored conversations can switch providers; the new provider loses the old one's
  hidden reasoning, which is acceptable.
- Features only one provider has (Claude's server tools, prompt-caching controls) need
  care to fit the neutral types.

## Alternatives considered

- **One adapter per provider**: more code for the same wire format.
- **Only the OpenAI-compatible API, including for Claude**: loses Claude-specific
  features (thinking, effort, refusal fallbacks) and the official SDK.
- **A third-party multi-provider library**: another dependency to trust and wait on for
  new provider features; the trait is small enough to own.
