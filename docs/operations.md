# Operations

Installing, updating and running Friday on your own machines, and fixing common
problems. Configuration details are in [configuration.md](configuration.md).

## Install

Needs Rust 1.94.1 or later (<https://rustup.rs>) and, for the desktop app, Node.js 22 or
later (<https://nodejs.org>). Without Node.js, everything but the app is installed.

On Linux, also a C compiler, and the development files for the keychain and the app. On
Debian or Ubuntu:

```sh
sudo apt install build-essential pkg-config libdbus-1-dev \
    libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
```

```sh
git clone <this repository> friday && cd friday
scripts/install.sh
friday auth set gemini        # paste a key from https://aistudio.google.com/apikey
friday                        # chat
```

`scripts/install.sh`:

1. Builds release binaries and installs `friday` and `fridayd` into `~/.cargo/bin`.
2. Writes a starter config if there isn't one (`friday config init`).
3. Builds and installs the desktop app: `~/Applications/Friday.app` on macOS; on Linux
   `~/.cargo/bin/friday-desktop` with an entry in the applications menu. If this fails, the
   rest is still installed.
4. Installs the background service and (re)starts it:
   - macOS: a launchd agent, `~/Library/LaunchAgents/dev.friday.fridayd.plist`, from
     `packaging/dev.friday.fridayd.plist`.
   - Linux: a systemd user service, `~/.config/systemd/user/fridayd.service`, from
     `packaging/fridayd.service`.
5. Waits for the daemon and prints `friday status`.

Options: `--no-service` leaves the service alone; `--no-app` leaves the app out;
`--uninstall` stops the service and removes the programs and the app, keeping your config,
database and keychain entries.

## Update

Pull the changes and run the installer again:

```sh
git pull && scripts/install.sh
```

On macOS, the installer reopens the app if it was open (a message you were still typing is
lost). On Linux, quit it and open it again.

The database upgrades itself on first open (migrations, [data-model.md](data-model.md)).
An older Friday refuses to open a database written by a newer one.

## The service

| Task | macOS | Linux |
| --- | --- | --- |
| Status | `friday status` | `friday status` |
| Restart | `launchctl kickstart -k gui/$(id -u)/dev.friday.fridayd` | `systemctl --user restart fridayd` |
| Stop until next login | `launchctl bootout gui/$(id -u)/dev.friday.fridayd` | `systemctl --user stop fridayd` |
| Start again | `launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/dev.friday.fridayd.plist` | `systemctl --user start fridayd` |
| Logs | `tail -f ~/Library/Logs/friday/fridayd.log` | `journalctl --user -u fridayd -f` |

`friday daemon start` starts it on either system, if it isn't running. Without an installed
service it runs `fridayd` directly, logging to `fridayd.log` in the data folder.

launchd's `KeepAlive` restarts the daemon if it exits, so stopping it on macOS means
`bootout`. Running `scripts/install.sh` again also restarts it.

To run the daemon in a terminal instead (handy while developing): stop the service,
then run `fridayd` (Ctrl-C to stop; `RUST_LOG=debug fridayd` for more detail).

## Data

| Data | Where | Backup |
| --- | --- | --- |
| Conversations, work board, schedule, audit log | `friday.db` in the data folder | `sqlite3 friday.db ".backup friday-backup.db"` (safe while running), or copy the file while the daemon is stopped. |
| Notes | `notes.md` in the data folder | Copy it. |
| Settings | `friday.toml` | Copy it. |
| Keys | OS keychain | Not backed up by Friday; re-enter with `friday auth set`. |

Useful queries (`sqlite3 friday.db`):

```sql
SELECT at, tool, outcome, detail FROM audit_log ORDER BY id DESC LIMIT 20;
SELECT title, status, priority, due FROM tasks WHERE status NOT IN ('done', 'dropped');
SELECT id, title, updated_at FROM conversations ORDER BY updated_at DESC LIMIT 10;
```

## A test instance

To try something without touching your real data or the running service:

```sh
export FRIDAY_DATA_DIR=/tmp/friday-test FRIDAY_CONFIG=/tmp/friday-test/friday.toml
fridayd &          # its own database and socket in /tmp/friday-test
friday status
```

The app uses the same variables, and may run next to your usual one:
`~/Applications/Friday.app/Contents/MacOS/friday-desktop` (or `npm run app` in
`apps/desktop`).

## Troubleshooting

| Symptom | Cause and fix |
| --- | --- |
| `friday status` keeps saying "Loading the model provider…" | macOS is asking whether `fridayd` may read its key from the keychain. Look for the dialog; choose **Always Allow**. It can ask again after each update, because macOS treats a rebuilt binary as a new program. |
| `friday: command not found` | `~/.cargo/bin` isn't on your `PATH`. Open a new terminal (rustup adds it to your shell profile), or run `source ~/.cargo/env`. |
| "no key is saved for `gemini`" | Run `friday auth set gemini`. |
| "fridayd is older than this program" | The daemon and the client were built from different versions. Run `scripts/install.sh`. |
| "fridayd isn't running; using an in-process agent" | Fine for chatting. To start the daemon: `friday daemon start`. |
| The app says "Friday isn't running" | Press **Start Friday**, or `friday daemon start`. If it can't start, see the logs above. |
| The app says "Friday can't connect" and mentions versions | The app and `fridayd` were built from different versions. Run `scripts/install.sh`. |
| The installer says the app was left out | It says what's missing. Install that and run it again. |
| "fridayd is already running" | Another daemon owns the socket. `friday status` shows it; stop it before starting another. |
| "the database is from a newer Friday" | You ran an older build against data from a newer one. Update (`git pull && scripts/install.sh`). |
| qwen3 on Ollama takes minutes to answer | It's thinking silently. Set `reasoning_effort = "none"` for that provider. |
| A key in the shell profile isn't picked up by the service | launchd and systemd don't read your shell profile. Use `friday auth set` instead. |
