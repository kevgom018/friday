# Configuration

Everything you can set, and where Friday keeps its files. Code:
`crates/friday-domain/src/settings.rs` (what the settings are) and `settings.rs` and
`paths.rs` in `crates/friday-infrastructure/src/`. The annotated
template is `friday.example.toml` at the repository root.

Friday writes your file once, from that template. Updates never change it, and don't need to: a
setting that isn't in it has the default listed here. Add one only to change it.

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
fallback_models = ["gemini-4-hydrogen", "gemini-3.8-flash"]
api_key_env = "GEMINI_API_KEY"
```

### Top level

| Key | Default | Meaning |
| --- | --- | --- |
| `default_provider` | `"gemini"` | The provider Friday uses. Must name an entry under `[providers]`, or loading fails. |
| `private_provider` | none | The provider for conversations with private content in them, such as email or grades. Without it, that's `default_provider` too. If it fails, Friday doesn't fall back to the other one ([ADR 0023](decisions/0023-private-conversations.md)). |
| `offline_provider` | none | The provider that answers while the one that should can't be reached, also in private conversations. Its `base_url` has to be on this computer (`localhost`, `127.0.0.1` or `[::1]`), and its model can't be one of Ollama's cloud, or loading fails. Without it, Friday waits for the internet ([ADR 0049](decisions/0049-a-local-model-without-internet.md), [setting it up](operations.md#a-local-model-for-when-the-internet-is-down)). |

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
| `fallback_models` | no | Models of the same provider that take over, in this order, when the daily allowance of the one before is used up, until it starts again ([ADR 0036](decisions/0036-the-next-model-at-the-daily-limit.md)). Recognized for Gemini. Without it, or with `[]`, Friday stops at the limit. |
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

### [search]

The service Friday searches the web with. You only need this to change something.

| Key | Default | Meaning |
| --- | --- | --- |
| `kind` | `"tavily"` | The only one so far. |
| `base_url` | `"https://api.tavily.com"` | Where it is. Your key is sent there. |
| `api_key_env` | `"TAVILY_API_KEY"` | An environment variable to read the key from. If it's unset, the keychain entry `tavily` is used. |

### [moodle]

The Moodle site Friday reads, once you sign in with `friday integrations connect moodle` or
Settings → Connections. You only need this for another school's site.

| Key | Default | Meaning |
| --- | --- | --- |
| `url` | `"https://online.upr.edu"` | The site's address. Your sign-in is sent there. |
| `token_env` | `"MOODLE_TOKEN"` | An environment variable to read the token from. If it's unset, the keychain entry `moodle` is used. |

### [google]

Nothing here has to be set: signing in does it all.

| Key | Default | Meaning |
| --- | --- | --- |
| `sign_in_env` | `"GOOGLE_SIGN_IN"` | An environment variable with what signing in would save in the keychain, for a computer without one: `{"client": {"id": "...", "secret": "..."}, "refresh_token": "..."}`. |
| `plan_sign_in_env` | `"GOOGLE_PLAN_SIGN_IN"` | The same, for writing the plan to Google Calendar. Its keychain entry is `google-plan`. |

### [outlook]

Nothing here has to be set, except `tenant` for a client that only one organization can use.

| Key | Default | Meaning |
| --- | --- | --- |
| `tenant` | `"organizations"` | Who can sign in: any organization, or one, by its domain, such as `"upr.edu"`. |
| `sign_in_env` | `"OUTLOOK_SIGN_IN"` | An environment variable with what connecting would save in the keychain: `{"calendar_link": "..."}`, or the same as Google's without the secret. |

### [mail]

Nothing to set. Which account in the Mac's Mail app Friday reads is chosen with `friday integrations connect mail` or in Settings →
Connections, and there's no sign-in to keep. `test_program` is for Friday's own tests: it's run in the place of `osascript`.

### [planner]

When and how you like to work. Friday plans blocks of work around your events, routines and sleep.
Settings → Planning and `friday settings set` change these too.

| Key | Default | Meaning |
| --- | --- | --- |
| `study_hours` | `"09:00-21:00"` | The part of a day in which work can be planned, in local time, or `"off"`. It can end after midnight: `"18:00-01:00"`. |
| `longest_block_minutes` | `90` | The longest block of work. |
| `shortest_block_minutes` | `30` | The shortest, except for what's left of a task. |
| `break_minutes` | `15` | Between two blocks. |
| `daily_minutes` | `180` | Most work to plan in one day. |
| `buffer_hours` | `24` | How long before its deadline work should be done. |
| `suggest` | `true` | Whether Friday suggests by herself how to prepare for new exams, and how long new assignments take. That asks the model at most five times a night. |

`[planner.days]` has the days that are different, such as `sat = "10:00-14:00"` or `sun = "off"`.

### [backup]

Change it with `friday backup on` and `off`, or in Settings → Backups.

| Key | Default | Meaning |
| --- | --- | --- |
| `nightly` | `false` | Back up every night, or when the computer next wakes. Needs a passphrase (`friday backup passphrase`). |
| `folder` | iCloud Drive → Friday on a Mac; none elsewhere | Where they go: a whole path, or one that starts with `~/`. The folder above it has to exist. |
| `keep` | `14` | How many to keep. Older ones are deleted. |
| `passphrase_env` | `"FRIDAY_BACKUP_PASSPHRASE"` | An environment variable with the passphrase, for computers without a keychain. |

With `FRIDAY_DATA_DIR` set, the usual folder is `backups` in there.

### [cloud]

The encrypted copy in Supabase ([setting it up](operations.md#the-cloud-copy)). Whether it's on isn't here but in the database, since it
says what this computer has sent: `friday cloud on` and `off`, or Settings → Cloud copy.

| Key | Default | Meaning |
| --- | --- | --- |
| `space_mb` | `500` | How big the database there may get, at least 100. 500 is Supabase's Free plan. Friday warns at 60 % and 80 %, and at 95 % sends only deletions. |
| `connection_env` | `"FRIDAY_SUPABASE"` | An environment variable with the connection string, for computers without a keychain. |
| `certificate` | none | A file with the certificate of the server's authority, for a Postgres that isn't Supabase's. Friday has Supabase's. The server's certificate is always checked. |

### [remote]

Change it with `friday remote on` and `off`, or in Settings → Devices. [Setting it up](operations.md#use-friday-from-your-phone)
takes more than this.

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Listen for devices that you've paired. |
| `address` | none | Where they find this computer: `https://` and a name, without anything after it. Needed to turn it on. |
| `port` | `7433` | Where Friday listens, on `127.0.0.1` only. Your private network has to publish this one. |
| `notify_after_seconds` | `20` | How long an approval waits before your phone is told. An hour at most. |
| `push_key_env` | `FRIDAY_PUSH_KEY` | An environment variable that has the key for signing notifications, instead of the keychain. Friday makes the key herself, so you don't need this. |

### [integrations.NAME]

An MCP server that Friday may use, once you connect it (`friday integrations connect NAME`, or
Settings → Connections). Listing it here starts nothing. `NAME` is up to 24 lowercase letters,
digits and hyphens, and not that of an account: `moodle`, `google`, `outlook` or `mail`.

```toml
[integrations.weather]
command = "/usr/local/bin/weather-mcp"
args = ["--units", "metric"]
trusted = false
```

| Key | Default | Meaning |
| --- | --- | --- |
| `command` | required | The program. A full path is safest: the service's `PATH` is shorter than your shell's. |
| `args` | none | Its arguments. Never a key: other programs can see them. |
| `trusted` | `false` | Whether to believe the server when it says that a tool only reads. If not, Friday asks before every call ([ADR 0021](decisions/0021-permission-per-call.md)). |

The program runs as you, with access to your files, so list only ones you trust to run. It
gets a few ordinary environment variables (such as `PATH` and `HOME`) and none of the others,
so it can't see a key set there. Friday stops it after five minutes without use, and starts it
again when it's needed.

## Keys and tokens

Keys live in the OS keychain under the service `friday`, one account per name:

```sh
friday auth set gemini       # prompts without echoing; never put the key on the command line
friday auth set tavily
friday auth remove gemini
```

Or in the app: **Settings → Keys**.

| Account | Used by | Since |
| --- | --- | --- |
| `gemini` | The `gemini` provider | Phase 1 |
| `claude` | The `claude` provider (optional; `ant auth login` also works) | Phase 1 |
| any provider name | That provider | Phase 1 |
| `tavily` | Web search. Free at [app.tavily.com](https://app.tavily.com), without a card | Phase 4 |
| `moodle` | Moodle. Signing in saves it, and disconnecting removes it | Phase 4 |
| `google` | Google Calendar and Gmail. The same | Phase 4 |
| `google-client` | The Google Cloud client you created. It stays after disconnecting; `friday auth remove google-client` removes it | Phase 4 |
| `outlook` | UPR Outlook: the calendar link, or Microsoft's sign-in. As `moodle` | Phase 4 |
| `cloud-copy-key` | The cloud copy. Friday makes this key herself, and the copy has it too, encrypted with your passphrase | Phase 11 |
| `backup-passphrase` | Backups and the cloud copy. **Keep it somewhere else too**: without it they can't be opened. `friday backup passphrase` changes it | Phase 10 |
| `cloud-passphrase` | The passphrase of a copy that this computer is taking over, if it isn't the one here. Becomes `backup-passphrase` when that's done | Phase 11 |
| `supabase` | The connection of the cloud copy, with the password of the role `friday_copy` | Phase 11 |
| `outlook-client` | The client you registered with Microsoft. As `google-client` | Phase 4 |

On macOS, look for them in the Keychain Access app (search "friday"). The first time
`fridayd` reads one, macOS asks to allow it: choose **Always Allow** (it may ask again
after an update).

`friday auth` tells a running `fridayd` to read the key again; no restart needed. After
editing `friday.toml` by hand, restart it.

## Environment variables

| Variable | Effect |
| --- | --- |
| `FRIDAY_CONFIG` | Use this config file instead of the default location. `--config` overrides it. |
| `FRIDAY_DATA_DIR` | Use this folder for the database, notes and the socket, and keychain entries of its own. For test or development instances that must not touch your real data. |
| `RUST_LOG` | Log level, such as `debug` or `friday_core=debug`. Default `info` for `fridayd`, `warn` for `friday` and the app. |
| `GEMINI_API_KEY` (or whatever `api_key_env` names) | A provider key, instead of the keychain. A daemon started by launchd or systemd doesn't see variables from your shell profile, so prefer the keychain. |
| `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` | Claude credentials read by the SDK. |

## Command-line options

The app has no options and takes only the environment variables above.

`friday` and `fridayd` accept `--config <file>` and `--socket <path>`. `fridayd --help` and
`friday --help` list everything.
