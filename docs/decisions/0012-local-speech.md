# 0012. Local speech only

- **Status**: Accepted (implemented in Phase 6)
- **Date**: 2026-12-22
- **Requirements**: FR-42, NFR-4, NFR-11

## Context

Friday will be voice-activated by a wake word, listen continuously for it, and answer
aloud in a female voice. Cloud speech services sound better but cost money, add latency,
and would send audio from the user's room to a third party. The target machine (M4,
16 GB) can run small speech models.

## Decision

All speech runs locally: a local wake-word model, voice activity detection,
**whisper.cpp** (via `whisper-rs`) for speech-to-text, and **Piper** for text-to-speech.

## Consequences

- No audio leaves the machine; no per-minute cost; works offline.
- Voice quality is below the best cloud voices; Piper voices are chosen for clarity.
- Memory competes with a local LLM; when using one, model sizes must be chosen to fit.
- The speech engines are behind traits, so a cloud option can be added later if wanted.

## Alternatives considered

- **Cloud speech (ElevenLabs, cloud Whisper)**: better quality, but cost, latency and
  privacy.
- **The OS's built-in speech**: inconsistent across macOS and Linux and hard to control.
