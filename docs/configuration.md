# Configuration

Everything you can set, and where Friday keeps its files. Code:
`crates/friday-domain/src/settings.rs` (what the settings are) and `settings.rs` and
`paths.rs` in `crates/friday-infrastructure/src/`. The annotated
template is `friday.example.toml` at the repository root.

## Files and folders

| What | macOS | Linux |
| --- | --- | --- |
| Config file `friday.toml` | `~/Library/Application Support/friday/` | `~/.config/friday/` |
| Data folder: `friday.db`, `notes.md` | `~/Library/Application Support/friday/` | `~/.local/share/friday/` |
| Daemon socket `fridayd.sock` | the data folder | `$XDG_RUNTIME_DIR/friday/` (the data folder if unset) |
| The app's window and appearance | `~/Library/Application Support/dev.friday.desktop/`, `~/Library/WebKit/dev.friday.desktop/` | `~/.local/share/dev.friday.desktop/` |
| Daemon log (when installed as a service) | `~/Library/Logs/friday/fridayd.log` | `journalctl --user -u fridayd` |

`friday config path` prints where the config file is. `friday config init` writes the
example there if none exists. A `friday.toml` in the repository is **not** read (it's in
`.gitignore` so a copy can't be committed by accident).

With no config file, Friday uses the built-in defaults: Gemini, with Claude also
configured.

## friday.toml

```toml
default_provider = "gemini"        # which [providers.*] entry to use

[assistant]
name = "Friday"
user_name = "boss"                 # what Friday calls you
# persona = "Speak Spanish when I do."
max_tokens = 16000
max_steps = 12
history_messages = 200

[providers.gemini]
kind = "openai_compatible"
base_url = "https://generativelanguage.googleapis.com/v1beta/openai"
model = "gemini-helium"
api_key_env = "GEMINI_API_KEY"
```

### Top level

| Key | Default | Meaning |
| --- | --- | --- |
| `default_provider` | `"gemini"` | The provider Friday uses. Must name an entry under `[providers]`, or loading fails. |

### [assistant]

| Key | Default | Meaning |
| --- | --- | --- |
| `name` | `"Friday"` | The assistant's name, used in the system prompt. |
| `user_name` | none ("the user") | What Friday calls you. |
| `persona` | none | Extra standing instructions appended to the system prompt. |
| `max_tokens` | `16000` | Most tokens per model reply (thinking included for models that think). |
| `max_steps` | `12` | Most model calls for one request before Friday gives up. |
| `history_messages` | `200` | Past this many messages in the model context, the context restarts ([ADR 0007](decisions/0007-restart-context-instead-of-trimming.md)). |

### [providers.NAME]

You choose `NAME`; it's also the keychain account for the provider's key. `kind` picks
the adapter.

**`kind = "openai_compatible"`**: Gemini, Ollama, vLLM, OpenAI, LM Studio...

| Key | Required | Meaning |
| --- | --- | --- |
| `base_url` | yes | The API root, without `/chat/completions`. |
| `model` | yes | Model id as the server knows it. Use one that supports tool calls. |
| `api_key_env` | no | An environment variable to read the key from. If it's unset or empty, the keychain entry `NAME` is used. Local servers usually need no key. |
| `reasoning_effort` | no | Sent as `reasoning_effort`. Gemini: `minimal`, `low`, `medium`, `high`, `xhigh` (support varies by model). qwen3 on Ollama: `"none"` turns off slow silent thinking. |

**`kind = "anthropic"`**: Claude through the official SDK.

| Key | Default | Meaning |
| --- | --- | --- |
| `model` | `"claude-opus-5-5"` | |
| `effort` | `"medium"` | `low`, `medium`, `high`, `xhigh` or `max`. Lower is faster and cheaper. |
| `fallbacks` | `true` | If Claude declines a request, the API retries it on a fallback model in the same call. |

Claude credentials, first match wins: the keychain entry `NAME` (from `friday auth set
claude`), then `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, or an `ant auth login`
sign-in. Usage is billed to the Claude Console organization, not a claude.ai plan.

## Keys and tokens

Keys live in the OS keychain under the service `friday`, one account per name:

```sh
friday auth set gemini       # prompts without echoing; never put the key on the command line
friday auth set moodle
friday auth remove gemini
```

Or in the app: **Settings → Keys**.

| Account | Used by | Since |
| --- | --- | --- |
| `gemini` | The `gemini` provider | Phase 1 |
| `claude` | The `claude` provider (optional; `ant auth login` also works) | Phase 1 |
| any provider name | That provider | Phase 1 |
| `moodle` | The Moodle integration (stored now, used in Phase 4) | Phase 4 |

On macOS, look for them in the Keychain Access app (search "friday"). The first time
`fridayd` reads one, macOS asks to allow it: choose **Always Allow** (it may ask again
after an update).

`friday auth` tells a running `fridayd` to read the key again; no restart needed. After
editing `friday.toml` by hand, restart it.

## Environment variables

| Variable | Effect |
| --- | --- |
| `FRIDAY_CONFIG` | Use this config file instead of the default location. `--config` overrides it. |
| `FRIDAY_DATA_DIR` | Use this folder for the database, notes and the socket. For test or development instances that must not touch your real data. |
| `RUST_LOG` | Log level, such as `debug` or `friday_core=debug`. Default `info` for `fridayd`, `warn` for `friday` and the app. |
| `GEMINI_API_KEY` (or whatever `api_key_env` names) | A provider key, instead of the keychain. A daemon started by launchd or systemd doesn't see variables from your shell profile, so prefer the keychain. |
| `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` | Claude credentials read by the SDK. |

## Command-line options

The app has no options and takes only the environment variables above.

`friday` and `fridayd` accept `--config <file>` and `--socket <path>`. `fridayd --help` and
`friday --help` list everything.
