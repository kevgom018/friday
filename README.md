# Friday

A personal AI assistant that runs on your own computers: it reads your schedule,
deadlines and coursework, and turns your goals into concrete next steps. Voice-first
eventually; terminal-first for now.

The original Python "Blue Drop" organizer is archived at the `blue-drop-archive` tag.

## Status

Phase 1 of the plan: a daemon and CLI that chat with tools.

| Phase | What | State |
|---|---|---|
| 0 | Cargo workspace, CI on macOS and Linux | done |
| 1 | Daemon, config, Claude + OpenAI-compatible providers, agent loop, REPL | done |
| 2 | SQLite state and audit log; tasks, events, goals, routines | next |
| 3 | Read-only calendar, email and Moodle | |
| 4 | Planner and calendar writes behind confirmation | |
| 5 | Voice: wake word, speech-to-text, text-to-speech | |
| 6 | Proactive briefings, menu-bar app | |
| 7 | Coding sessions via Claude Code | |
| 8 | Several machines; Windows | |

## Layout

```
crates/
  friday-core/   config, LLM providers, tools, agent loop, IPC protocol
  fridayd/       the always-on daemon (Unix socket server)
  friday-cli/    the `friday` command
packaging/       launchd and systemd service files
friday.example.toml
```

## Getting started

1. Install Rust 1.94.1 or later: <https://rustup.rs>.
2. Give Friday access to Claude, using either of these:
   - `ant auth login` (Anthropic's CLI: `brew install anthropics/tap/ant`). This is a
     browser sign-in to a Claude Console account; there's no key to copy.
   - A Console API key: run `friday auth set claude` to save it in your OS keychain,
     or set `ANTHROPIC_API_KEY`.

   API usage is billed to your Claude Console organization, not to a claude.ai plan.
   To run free on your own machine, set `default_provider = "ollama"` instead.
3. Build and run:

   ```sh
   cargo run -p friday-cli -- config init   # writes friday.toml; edit it to taste
   cargo run -p fridayd                     # in one terminal
   cargo run -p friday-cli                  # in another
   ```

   Without the daemon running, `friday` runs the agent in-process.

## Providers

Set in `friday.toml` (see `friday.example.toml`):

- `kind = "anthropic"`: Claude via the official Anthropic Rust SDK. This is the default
  (`claude-opus-5-5` at medium effort, with server-side refusal fallbacks).
- `kind = "openai_compatible"`: Ollama, vLLM, OpenAI, LM Studio or anything else that
  serves `/v1/chat/completions`. Use a model that supports tool calls.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```
