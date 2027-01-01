# 0005. Secrets only in the OS keychain

- **Status**: Accepted
- **Date**: 2026-12-21
- **Requirements**: NFR-5

## Context

Friday needs API keys (Gemini, Claude, vLLM) and, from Phase 4, tokens for Moodle,
Google and Microsoft. The old repository kept a token in `api_token.txt`. Config files
get copied, shared and committed; the owner wants Friday on several machines.

## Decision

Keys and tokens live only in the OS keychain (macOS Keychain, Linux Secret Service,
Windows Credential Manager) through the `keyring` crate, under the service `friday` with
one account per provider or integration name. `friday auth set NAME` prompts without
echoing; keys never go on the command line, in `friday.toml`, in the repository or in
logs. An environment variable named in the config (`api_key_env`) is an opt-in
alternative, mainly for development and CI.

## Consequences

- The config file is safe to share and back up.
- macOS asks the user to allow `fridayd` to read a key the first time, and again after
  updates (a rebuilt binary counts as a new program). Since
  [ADR 0045](0045-signed-programs-on-macos.md) the installer signs the programs if it can,
  so that an approval outlives an update.
- Headless Linux servers without a Secret Service need the environment-variable route.
- Keys aren't part of Friday's backups; the user re-enters them on a new machine.

## Alternatives considered

- **Keys in `friday.toml`**: simple but easy to leak.
- **An encrypted file with a master password**: another secret to manage, and a prompt
  at every daemon start.
- **Environment variables only**: launchd and systemd services don't read the shell
  profile, so they'd need the key copied into service files.
