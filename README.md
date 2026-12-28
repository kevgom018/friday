# Friday

A personal AI assistant that runs on your own computers: it reads your schedule,
deadlines and coursework, and turns your goals into concrete next steps. Voice-first
eventually; terminal-first for now.

The original Python "Blue Drop" organizer is archived at the `blue-drop-archive` tag.

## Status

Phase 1 of the plan: a daemon and CLI that chat with tools.

| Phase | What | State |
| --- | --- | --- |
| 0 | Cargo workspace, CI on macOS and Linux | done |
| 1 | Daemon, config, Claude + OpenAI-compatible providers, agent loop, REPL | done |
| 2 | SQLite: saved chats, tasks, events, goals, routines, audit log; live event stream | next |
| 3 | Desktop app (Tauri + TypeScript): chats, work board, approvals | |
| 4 | Read-only calendar, email (Google and Outlook) and Moodle | |
| 5 | Planner and calendar writes behind confirmation | |
| 6 | Voice, all local: wake word, whisper.cpp, Piper | |
| 7 | Proactive briefings, menu-bar icon, Today view | |
| 8 | Coding sessions via Claude Code | |
| 9 | Several machines; Windows | |

## Layout

```text
crates/
  friday-core/   config, LLM providers, tools, agent loop, IPC protocol
  fridayd/       the always-on daemon (Unix socket server)
  friday-cli/    the `friday` command
packaging/       launchd and systemd service files
scripts/         install.sh: build, install and (re)start Friday
friday.example.toml
```

## Getting started

1. Install Rust 1.94.1 or later: <https://rustup.rs>.
2. Give Friday a model. The default is Gemini:
   - Create a key at <https://aistudio.google.com/apikey> and save it in your OS keychain
     with `friday auth set gemini` (or set `GEMINI_API_KEY`). On the free tier, Google
     may use what you send to improve its products.

   Or switch `default_provider` in `friday.toml`:
   - `"claude"`: run `ant auth login` (Anthropic's CLI: `brew install anthropics/tap/ant`),
     a browser sign-in to a Claude Console account, or save a Console API key with
     `friday auth set claude`. Usage is billed to your Console organization, not a claude.ai plan.
   - `"ollama"`: free and private, on your own machine.
3. Install and start it:

   ```sh
   scripts/install.sh       # builds, installs `friday` and `fridayd`, starts fridayd at login
   friday                   # chat
   ```

   Run `scripts/install.sh` again after any change to update. `--no-service` installs
   without the background service; `--uninstall` removes it all except your config and keys.
   Without the daemon running, `friday` runs the agent in-process.

   Your settings live in the file `friday config path` prints
   (`~/Library/Application Support/friday/friday.toml` on macOS), not in this repo.
   `friday.example.toml` is only the template that `friday config init` copies there.
   The first time fridayd reads a key, macOS asks to allow keychain access: choose Always Allow.

## Providers

Set in `friday.toml` (see `friday.example.toml`):

- `kind = "openai_compatible"`: Gemini (the default, `gemini-helium`), Ollama, vLLM, OpenAI,
  LM Studio or anything else that serves `/v1/chat/completions`. Use a model that supports
  tool calls. Provider-specific data on tool calls, such as Gemini's thought signatures,
  is kept and sent back.
- `kind = "anthropic"`: Claude via the official Anthropic Rust SDK (`claude-opus-5-5` at
  medium effort, with server-side refusal fallbacks).

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```
