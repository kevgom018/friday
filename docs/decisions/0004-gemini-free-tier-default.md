# 0004. Gemini API free tier as the default model

- **Status**: Accepted. Supersedes the original default of Claude (2026-12-21).
- **Date**: 2026-12-23
- **Requirements**: FR-51, NFR-11, NFR-4

## Context

The first plan made the Claude API the default. Claude API usage is billed to a Claude
Console organization, separately from a claude.ai subscription. The owner has access to
Google's Gemini API free tier and asked for it to be the default. Google offers an
OpenAI-compatible endpoint, so the existing adapter can talk to it.

## Decision

The default provider is `gemini`: kind `openai_compatible`, base URL
`https://generativelanguage.googleapis.com/v1beta/openai`, model `gemini-helium`, key
from `GEMINI_API_KEY` or the keychain entry `gemini`. Claude stays configured as an
alternative. The OpenAI-compatible adapter keeps tool calls' `extra_content` (Gemini's
thought signatures) and sends it back, which newer Gemini models require.

## Consequences

- Everyday use costs nothing.
- **Privacy trade-off**: on the free tier, Google may use submitted content to improve
  its products. That's acceptable for general chat, but email, calendar and Moodle data
  will flow through the model from Phase 4. Before then, decide whether to move to the
  paid tier (content not used), route private requests to a local model, or accept it.
  Tracked in [plan.md](../plan.md#open-questions).
- The free tier has rate limits; heavy use (planner runs, voice) may hit them. At a daily one, another model takes
  over ([ADR 0036](0036-the-next-model-at-the-daily-limit.md)).
- Gemini reasoning can't be turned off on its newer models; `reasoning_effort` tunes it.

## Alternatives considered

- **Claude API by default**: strong at tool use, but costs money for everyday use.
- **Ollama by default**: free and private, but slower and weaker at multi-step tool use
  on a 16 GB machine (qwen3:8b), and needs Ollama running.
