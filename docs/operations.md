# Operations

Installing, updating and running Friday on your own machines, and fixing common
problems. Configuration details are in [configuration.md](configuration.md).

## Install

Needs Rust 1.94.1 or later (<https://rustup.rs>) and, for the desktop app, Node.js 22 or
later (<https://nodejs.org>). Without Node.js, everything but the app and the page for
phones is installed.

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
friday auth set tavily        # optional, for web search: https://app.tavily.com
friday                        # chat
```

`scripts/install.sh`:

1. Builds the page for phones, then release binaries, and installs `friday` and `fridayd` into `~/.cargo/bin`.
   On macOS it [signs them](#signing-on-macos), and the app too, if it can.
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

### Signing on macOS

macOS asks for your password when a program reads a key for the first time. Only if Friday is signed does it recognize her after
an update; otherwise it asks again for every key, each time ([ADR 0045](decisions/0045-signed-programs-on-macos.md)). The
installer signs her by itself if this Mac has a certificate. To get one, free:

1. In Xcode, open **Xcode → Settings → Apple Accounts** (**Accounts** in older versions) and add your Apple Account.
2. Choose your team, then **Manage Certificates… → + → Apple Development**.
3. Run `scripts/install.sh`. The first time, macOS asks whether `codesign` may use the key, and then once more for each of Friday's
   keys. Type your Mac password and choose **Always Allow** each time.

- **It's valid for a year.** The installer warns you in the last 30 days. Make a new one the same way, with the same Apple Account, and install
  again. If you forget, Friday keeps working and can still be updated, but macOS asks for the keys again after each update until there's a new one.
- **With certificates of several teams**, the installer keeps to the team that signed the installed `fridayd`, or asks. To choose, give the first
  characters of one in `security find-identity -v -p codesigning`: `FRIDAY_SIGN_WITH=1A2B3C4D scripts/install.sh`. With `none`, nothing is signed.
- **Don't give the installed programs to anybody**: your certificate is inside, with your name and email.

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

[Backups](features.md#backups) have the first three. By hand:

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

## Backups

Turn them on once: `friday backup passphrase`, then `friday backup on` ([what's in one](features.md#backups)).

**To restore**, run `friday restore` with a name from `friday backup list` or the path of a file, or use Settings →
Backups → Restore. It shows what's in the backup and asks. `fridayd` starts again by itself.

**On another computer**: install Friday, copy the backup there, and run `friday restore PATH`. Then save your keys
(`friday auth set …`), sign in to your accounts, and run `friday backup passphrase`.

**To take back a restore**: stop the daemon, move `friday.db`, `friday.db-wal` and `friday.db-shm` somewhere else, and
move the files in `before-restore-…` (in the data folder) back. The devices of that day come back too, so revoke any that you had
revoked since. Delete that folder when you don't need it any more: it
isn't encrypted, just as the database isn't.

**Without Friday**, a backup opens with [age](https://age-encryption.org): `age --decrypt FILE | tar -x`.

## The cloud copy

An encrypted copy in a Supabase project of your own ([what it does](features.md#the-cloud-copy)). You do these steps once. Friday never
needs your Supabase account, and no key or password goes anywhere but your keychain.

1. **Make a backup**, and check that you have its passphrase somewhere else than on this computer. The cloud copy uses the same one.

   ```sh
   friday backup passphrase      # only if you don't have one yet
   friday backup
   ```

2. **Create a project** in [Supabase's dashboard](https://supabase.com/dashboard), only for this, on the Free plan. Choose a region near you.
   Supabase asks for a database password: let it make one and save it in your password manager. Friday doesn't use that one.
   If it offers to turn off the Data API, do: Friday doesn't need it.
3. **Make the script.** `friday cloud script` asks for a password for Friday's own role, twice: at least 16 letters and digits. Your
   password manager can make one. The script only has what tells whether it's right.

   ```sh
   friday cloud script | pbcopy          # on a Mac, straight to the clipboard
   ```

4. **Run it**: in the project, open **SQL Editor**, paste all of it, and press **Run**. It should say "Success". Running it
   again is harmless. If Supabase warns that it changes roles or rights, that's what it's for.
5. **Get the connection**: press **Connect** at the top of the project and choose **Session pooler**. (The direct connection only works with IPv6,
   and the transaction pooler, port 6543, doesn't work for this.) It looks like this:

   ```text
   postgresql://postgres.abcdefghijklmnop:[YOUR-PASSWORD]@aws-0-us-east-1.pooler.supabase.com:5432/postgres
   ```

   Change two things: `postgres.` before the project's name becomes `friday_copy.`, and `[YOUR-PASSWORD]` becomes the password of step 3.
   Do it in your password manager, not in a file.
6. **Save it**, typed or pasted into a hidden field:

   ```sh
   friday auth set supabase
   ```

7. **Turn it on**, and look how it's going:

   ```sh
   friday cloud on
   friday cloud
   ```

   The first copy takes from seconds to a few minutes. You can use Friday meanwhile, and stop her.

In the app, **Settings → Cloud copy → Set up** does steps 3 to 7.

**Is it really Supabase?** Friday only sends to a server whose certificate comes from Supabase's own authority, which she has inside
(`crates/friday-infrastructure/src/cloud/supabase-root-2021.crt`). You can compare it with the one in the dashboard, under Database Settings → SSL
Configuration. Its SHA-256 fingerprint is
`80:70:25:AD:50:D4:ED:21:9D:2C:9C:7D:29:9C:00:4F:82:4E:B0:0C:F7:F6:5A:FE:F6:07:D0:7B:72:E6:CA:FA`, and it's valid until April 26, 2031.

**Can others read it?** In the dashboard, the table `friday.records` has only names and contents that look like noise. Supabase's public keys don't reach
it at all.

**Is it all there?** `friday cloud check`, or **Check the copy** in the app, downloads the copy, opens every record and compares it with what's here. Do it once
after the first copy, and when you feel like it. Supabase's Free plan lets you download 5 GB a month.

**After restoring a backup**, Friday sends nothing until you've decided, as the copy may be newer. `friday cloud replace` shows both sides in numbers and writes what's here in
the place of the copy. `friday cloud take-over` goes back to what the copy has instead.

**Another passphrase**: `friday backup passphrase` changes it for the next backups and for the cloud copy. If somebody knew the old one,
also run `friday cloud replace`, which makes a new key.

**Another password for the role**: make the script again with the new password, run it, and save the new connection.

**Turning it off**: `friday cloud off` stops sending, and the copy stays as it is. `friday cloud off --delete` deletes it there first. Then you can delete the
project in the dashboard too.

**Pausing**: Supabase pauses a free project after a week with little activity, and writes an email first. Friday visits it several times a day, which should be
enough while the computer is on. If it was paused, restore it in the dashboard; Friday goes on by herself.

**An update of Friday that changes the database** keeps `friday.db.before-N` beside it, as always. To go back to the older Friday with that file, run `friday
cloud` afterwards: the copy is newer than that file, so Friday asks before she sends anything.

### Take over on another computer

For a new computer, or to change between two. On the old one, if it still runs, first look at `friday cloud`: it should say that everything was sent.

1. **Install the same Friday**, or a newer one, and open it once. An older one refuses the copy.
2. **Save the connection**, the same one as on the old computer, from your password manager:

   ```sh
   friday auth set supabase
   ```

3. **Take over**:

   ```sh
   friday cloud take-over
   ```

   It asks for the passphrase of the copy if this computer has another one or none. Then it shows when the copy last changed and how much there is on each side. **Look
   at the time and the numbers**: nothing else can tell you whether it's the newest. After your yes it downloads, checks, and starts again with everything in
   place. What was on this computer before is in `before-takeover-…` in the data folder.
4. **Do again what belongs to one computer**:
   - Keys: `friday auth set gemini`, `tavily` and the others that you use
   - Accounts: `friday integrations connect moodle`, and so on. For Outlook through the Mail app, choose the account again.
   - Google Calendar: writing the plan is off. Turn it on here only after the old computer has noticed, or two of them write there.
   - Your phone: `friday remote on` with this computer's address, and pair it again
   - Backups: `friday backup list` says where they go. Both computers may use the same folder, since the old one makes none any more.

In the app: **Settings → Cloud copy**, save the connection, then **Take over**.

**The old computer** notices at its next visit, within four hours or as soon as it has something to send, and only reads from then on. Without internet it doesn't know yet, so don't go on
working there. `friday cloud unsent` lists what it hadn't sent. Nothing merges that: read it there, and do again what matters on the new one.

**To go back**, run `friday cloud take-over` on the old computer. What it never sent is first written to `unsent-….json` in the data folder, and both the command and **Settings → Cloud
copy** say where. Friday never deletes that file. It isn't encrypted; delete it yourself when you don't need it.

**If Supabase is gone** and the computer you have only reads: `friday restore` with the newest backup makes it write again, and `friday cloud off` stops the questions. What happened
since that backup is still in `before-restore-…`.

**To take back a takeover**, move the files of `before-takeover-…` back as [after a restore](#backups). The copy stays with the last one who took it, so Friday only reads until
you take over or restore a backup.

## A local model for when the internet is down

Friday can go on with a model on this computer while the usual one can't be reached
([ADR 0049](decisions/0049-a-local-model-without-internet.md)). With [Ollama](https://ollama.com):

1. Choose a model that [can use tools](https://ollama.com/search?c=tools) and fits in the memory, and get it while there's internet: `ollama pull qwen3:8b`.
2. **Give it enough context.** With little memory for the model, Ollama uses only 4,096 tokens
   ([its rules](https://docs.ollama.com/context-length)) and quietly leaves out the rest. Friday's instructions and
   tools need about that much before you've said anything. 32,768 is a good start: in Ollama's app, move the slider for the context length in the settings. If you
   start it in a terminal: `OLLAMA_CONTEXT_LENGTH=32768 ollama serve`. More context needs more memory.
3. Check that `friday.toml` has it under `[providers.ollama]` with that model; the example file does.
4. Turn it on: `friday settings set --offline-provider ollama`, or Settings → Assistant → When the internet is down.
5. Try it: turn off Wi-Fi and ask something. The chat says which model answers. `ollama ps` shows the context that it got, and whether it
   runs on the graphics processor.

Ollama has to be running when you need it, so let it start at login. To make sure that it never uses its own cloud, set
`OLLAMA_NO_CLOUD=1` ([its FAQ](https://docs.ollama.com/faq)). Friday refuses such models anyway.

## Connect Google

Once, about five minutes ([why a client of your own](decisions/0026-google-sign-in.md)):

1. Open [this page of Google Cloud](https://console.cloud.google.com/auth/overview/personal?apis=ws,wsmcp,tasksmcp&clientType=desktop&isAgent=true)
   with the Google account Friday should read. Let it create a new project: this mode can't be changed
   later, and Friday's client shouldn't share one. The page also turns on the APIs that Friday needs.
2. Choose **Desktop app** as the application type, keep **Use this client for an AI-powered agent** ticked,
   accept the terms and press **Continue**.
3. Copy the **Client ID** and the **Client secret**. Google shows the secret only this once.
4. Run `friday integrations connect google`, or Settings → Connections → Connect. Give the ID and
   the secret, and allow everything on the page that opens.

**If you connected Google before**, you don't need another project, another client, or to sign in again. On each page,
look at the top that **Friday's project** is the one selected:

1. Turn on the [Gmail MCP API](https://console.cloud.google.com/flows/enableapi?apiid=gmailmcp.googleapis.com) and the
   [Google Calendar MCP API](https://console.cloud.google.com/flows/enableapi?apiid=calendarmcp.googleapis.com). The
   **Gmail API** and the **Google Calendar API** have to stay on too.
2. On the [clients' page](https://console.cloud.google.com/auth/clients), open the client that Friday reads with, and
   check that **Use this client for an AI-powered agent** is ticked. If it isn't, tick it and save. If Google doesn't
   let you change it, create another client in the same project, and give Friday that one.

It can take a few minutes to work.

If you lose the secret, add another in the [client's page](https://console.cloud.google.com/auth/clients)
and give Friday that one (**Use another client**, or `friday auth remove google-client` first).
Google deletes clients that aren't used for six months.

### Check Google first

Before an update that changes how Friday reads Google, compare the two without changing anything. From the
repository, with the new code and before installing it:

```sh
cargo run --release -p fridayd -- check-google
```

It uses the sign-in that Friday has (macOS may ask whether this program can use it: choose **Allow**), reads
your calendars, and prints only numbers. "Dates of repeating events" should be about as many as you have, and "gone
there" about 0. For Gmail it says how many of your 10 latest emails Friday finds, and whether she can read one. If many events are "held back", your school or company doesn't let programs like Friday read them: Friday
keeps them as they are, but won't see changes.

## The plan in Google Calendar

Optional, and apart from reading your calendar ([why](decisions/0033-the-plan-in-google-calendar.md)):

1. In [Google Calendar](https://calendar.google.com), next to "Other calendars", choose **+** → **Create new
   calendar**, and call it **Friday**.
2. Open [this page of Google Cloud](https://console.cloud.google.com/auth/overview/personal?apis=ws,wsmcp,tasksmcp&clientType=desktop&isAgent=true)
   with the same account, and **select the project you already have** for Friday, if it lets you: a new one isn't
   needed. Create a client in it for a **Desktop app**, with **Use this client for an AI-powered agent** ticked.
   The page also turns on the Google Calendar MCP API. The client that reads your calendar works here too, if you
   still have its secret; the sign-ins stay apart either way.
3. Copy the **Client ID** and the **Client secret**.
4. Run `friday plan calendar on`, or Settings → Connections → Plan in Google Calendar → **Turn on**. Give the
   ID and the secret, and allow what the page asks for. It says that Friday can change events in all your
   calendars, because Google has nothing narrower; she only writes to the one called Friday, and only deletes
   events that she made.

The Google Calendar API, which reading uses, has to be on in that project too. If the MCP API isn't on, [enable it](https://console.cloud.google.com/flows/enableapi?apiid=calendarmcp.googleapis.com)
for that project. `friday plan calendar on --saved` tries again without signing in, and `friday plan calendar
off` stops. Off leaves the events there, and the permission at Google: to take that back too, remove the
client at [myaccount.google.com/connections](https://myaccount.google.com/connections).

## Connect Outlook

There are two ways ([why](decisions/0028-outlook-two-ways.md)). Start with the first.

**A calendar link** (the calendar only):

1. In [Outlook on the web](https://outlook.office.com/calendar), signed in with your university
   account, open Settings → Calendar → Shared calendars.
2. Under "Publish a calendar", choose your calendar and the option that shows all the details, and
   press **Publish**. If that section isn't there, the university has turned it off.
3. Copy the **ICS** link, not the HTML one. Whoever has it can read your calendar: don't share it.
4. Run `friday integrations connect outlook`, or Settings → Connections → Connect, and paste it.

To take it back, press **Unpublish** in the same place. For the mail, [add it from the Mail app](#connect-mail-on-this-mac)
on a Mac. Elsewhere, set up forwarding to your Gmail under Settings → Mail → Forwarding, if the university allows it;
Friday then finds it there.

**Microsoft's sign-in** (the calendar and the mail). First find out whether the university allows it:
in [Graph Explorer](https://developer.microsoft.com/graph/graph-explorer), sign in with your
university account and try to consent to `Calendars.Read` and `Mail.Read`. If it says "Need admin
approval", this way is closed. Otherwise:

1. In [App registrations](https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade),
   with an Azure account that has a subscription (a free one works), create a registration for
   **Multiple Entra ID tenants**.
2. Under Authentication → Add Redirect URI → **Mobile and desktop applications**, add the custom
   address `http://localhost`. It needs no secret.
3. Copy the **Application (client) ID** from its overview.
4. Run `friday integrations connect outlook` and press Enter instead of pasting a link, or choose
   **Sign in with Microsoft** in the app. Give the ID, and sign in with your university account.

## Connect Mail on this Mac

For mail that works in Apple's Mail app and that Friday can't reach in any other way, such as UPR's
([why](decisions/0046-mail-through-the-mac.md)). Only on macOS.

1. Add the account in Mail, if it isn't there yet: Mail → Settings → Accounts → **+** → Microsoft Exchange.
2. Run `friday integrations connect mail`, or Settings → Connections → Mail on this Mac → **Connect**.
3. The first time, macOS asks whether `fridayd` may control Mail. Choose **Allow**.
4. Choose the account, and say whether it's your Outlook mail.

`friday integrations mail` shows which one is read, and `friday integrations mail --read NAME` changes it. Add `--outlook` or
`--not-outlook` to say whether it's your Outlook mail. An Outlook calendar link stays connected beside it.

To take it back, disconnect it. To take the permission back too, turn off Mail under `fridayd` in System Settings → Privacy &
Security → Automation.

**To check it without connecting anything**, from the repository. It prints only numbers: no names, subjects or texts.

```sh
cargo run --release -p fridayd -- check-mail          # the accounts, by number
cargo run --release -p fridayd -- check-mail 1 exam   # account 1: times, a search, and whether reading leaves an email unread
```

macOS asks about the terminal here, not about `fridayd`. Mark an email as unread first, for the last check.

**Until when.** Microsoft turns off what Mail uses for Exchange on April 1, 2027, and Apple says that
[an update of macOS 27](https://support.apple.com/en-us/149092) changes Mail to the new way. Install it when it comes. If the account stops working in
Mail, it stops in Friday too.

## Use Friday from your phone

The computer that Friday runs on has to be on and awake. The phone reaches it over [Tailscale](https://tailscale.com), a private
network between your own devices ([why](decisions/0014-remote-access-over-private-network.md)).

**Names first.** HTTPS puts the computer's name and your tailnet's name in a public list, for good. In Tailscale's
[admin console](https://login.tailscale.com/admin), before the next step:

1. **Machines** → your computer → **⋯** → **Edit machine name**: choose something that isn't about you, such as `desk`.
2. **DNS** → **Tailnet name**: if it has your name in it, choose **Rename tailnet…** and one of the random names.
3. **DNS** → **HTTPS Certificates** → **Enable HTTPS**.

**Then, on the computer:**

1. Publish Friday's port to your own devices. On a Mac with Tailscale from the App Store:

   ```sh
   /Applications/Tailscale.app/Contents/MacOS/Tailscale serve --bg 7433
   ```

   It prints the address, `https://desk.….ts.net`, and remembers this after a restart. Never use `funnel`: that's the open
   internet, and Friday refuses it.
2. `friday remote on --address https://desk.….ts.net`, or Settings → Devices.
3. `friday devices add iPhone`, or **Pair a device** in Settings → Devices. It shows a square to scan, and a code.

**Then, on the iPhone**, with Tailscale installed from the App Store and signed in to the same account:

1. Scan the square with the camera, and open the address in Safari.
2. Tap **Share**, choose **Add to Home Screen**, leave **Open as Web App** on, and tap **Add**.
3. Open Friday from the Home Screen, type the code, and tap **Pair**. Safari has a pairing of its own, so do it there.

4. For notifications: **Approvals** → **Turn on notifications** → **Allow**. The first one comes at once. If none does, look in the
   iPhone's Settings → Notifications → Friday, and whether a Focus is on.

`friday status` says whether remote access is on, and for which devices.

### The Mac as a server

Keep it plugged in, with the lid open.

1. **System Settings → Battery → Options…** → turn on **Prevent automatic sleeping on power adapter when the display is off**.
   The display may go dark; the Mac stays awake.
2. In Tailscale's admin console: **Machines** → your computer → **⋯** → **Disable key expiry**. Otherwise it signs out by itself after
   some months.
3. After a restart, log in. Neither Friday nor Tailscale runs before that, so a macOS update at night leaves your phone without
   Friday until you do.

### If you lose the phone

Whoever unlocks it can read your chats and approve actions until you do the first step.

1. `friday devices revoke iPhone`, or Settings → Devices → **Revoke**. It works at once, also for a phone that is connected. If you
   aren't sure which one it was, `friday remote off` closes the door for all of them.
2. In Tailscale's admin console: **Machines** → the phone → **⋯** → **Remove**.
3. Mark it as lost in [Find My](https://www.icloud.com/find).
4. `friday audit`, or the audit log in the app, names the device for whatever it asked for or approved.

### Turning it off

**To turn it off**: `friday remote off`. To stop publishing the port too:
`/Applications/Tailscale.app/Contents/MacOS/Tailscale serve --https=443 off`.

## A test instance

To try something without touching your real data or the running service:

```sh
export FRIDAY_DATA_DIR=/tmp/friday-test FRIDAY_CONFIG=/tmp/friday-test/friday.toml
fridayd &          # its own database and socket in /tmp/friday-test
friday status
```

It has keys of its own too: with `FRIDAY_DATA_DIR` set, the keychain service is
`friday test instance <that folder>`, so `friday auth set` and `friday auth remove` can't touch
your real ones. Write the folder the same way every time. (Variables such as
`GEMINI_API_KEY` still work.)

The app uses the same variables, and may run next to your usual one:
`~/Applications/Friday.app/Contents/MacOS/friday-desktop` (or `npm run app` in
`apps/desktop`).

## Troubleshooting

| Symptom | Cause and fix |
| --- | --- |
| `friday status` keeps saying "Loading the model provider…" | macOS is asking whether `fridayd` may read its key from the keychain. Look for the dialog; type your Mac password and choose **Always Allow** (**Allow** is only for that once). If you chose **Deny**, restart `fridayd` to be asked again. |
| macOS asks for your password several times after every update | Friday isn't signed, so each build is a new program to macOS. The installer's last lines say why. See [Signing on macOS](#signing-on-macos). |
| `friday: command not found` | `~/.cargo/bin` isn't on your `PATH`. Open a new terminal (rustup adds it to your shell profile), or run `source ~/.cargo/env`. |
| "no key is saved for `gemini`" | Run `friday auth set gemini`. |
| "fridayd is older than this program" | The daemon and the client were built from different versions. Run `scripts/install.sh`. |
| "fridayd isn't running; using an in-process agent" | Fine for chatting. To start the daemon: `friday daemon start`. |
| The app says "Friday isn't running" | Press **Start Friday**, or `friday daemon start`. If it can't start, see the logs above. |
| The app says "Friday can't connect" and mentions versions | The app and `fridayd` were built from different versions. Run `scripts/install.sh`. |
| The installer says the app was left out | It says what's missing. Install that and run it again. |
| "fridayd is already running" | Another daemon owns the socket. `friday status` shows it; stop it before starting another. |
| "the database is from a newer Friday" | You ran an older build against data from a newer one. Update (`git pull && scripts/install.sh`). |
| An integration is "not working" | `friday integrations` (or Settings → Connections) says why. Fix that, then refresh it. The rest of Friday doesn't wait for it. |
| "it isn't answering as an MCP server" | The program started but doesn't speak MCP. Run its `command` in a terminal to see what it says: Friday doesn't log it, because it may quote private data. |
| "there is no program ..." for an integration that works in a terminal | launchd and systemd have a shorter `PATH` than your shell. Use the full path in `command` (`which <program>`). |
| Moodle "doesn't accept Friday's sign-in any more" | The sign-in ended; Moodle does that after some weeks. Run `friday integrations connect moodle`, or Settings → Connections → Sign in again. Your tasks and notes stay. |
| Google "doesn't accept Friday's sign-in any more" | You removed Friday from your account, changed something in the client, or the sign-in ended. Connect again; the client is remembered. |
| "Gmail doesn't let Friday in" | The Gmail MCP API isn't on in the client's project, or you left a box unticked. [Turn it on](https://console.cloud.google.com/flows/enableapi?apiid=gmailmcp.googleapis.com) and wait a few minutes, or sign in again. |
| Friday can't find an email that's in Gmail | Google keeps some from programs like Friday: spam, confidential, encrypted or suspicious ones, or by a rule of your school or company. Open it in Gmail. |
| Google's page says `client_user_mismatch` | Personal mode only works with the Google account that created the project. Choose that one in the browser. |
| "there's no calendar called "Friday"" | Friday writes only to a calendar that you made and own, with that name. See [The plan in Google Calendar](#the-plan-in-google-calendar). |
| "Google Calendar doesn't let Friday in" | The Google Calendar MCP API isn't on in the client's project, or you left a box unticked. [Turn it on](https://console.cloud.google.com/flows/enableapi?apiid=calendarmcp.googleapis.com), or sign in again. |
| "Google Calendar wants you to confirm this yourself" | Friday never confirms for you. Make that change in Google Calendar, or turn the copy off. |
| Events say "Not planned any more" | Their blocks were taken out of the plan, and Friday couldn't delete them by herself. Settings → Connections → Old events, or `friday plan calendar clean-up`, says why and tries again. One that isn't listed there may be a copy that you made, so delete it in Google Calendar. |
| Google asks whether to allow Friday to use `delete_event` | That's Google making sure that you agree. Friday never answers for you. **Allow once** deletes that one event; **Don't allow** keeps it. |
| A Google calendar is missing | Turn it on under Settings → Connections → Google → Choose calendars, or with `friday integrations calendars google --read NAME`. Those that only show "busy" can't be read. |
| A Google event is missing | If somebody outside your school or company made it, Google may not let programs like Friday read it. It can't be seen from here; your administrator decides that. |
| "Google Calendar sent a repeating event without its dates" | Google changed its answers. Friday stops copying instead of losing events; look for an update. |
| Microsoft says "Need admin approval" | Your university has to approve Friday, and usually won't for a personal program. Use [a calendar link](#connect-outlook). |
| "your calendar isn't published at that link any more" | Someone unpublished it, or the university turned publishing off. Publish it again and give Friday the new link. |
| Outlook's events only say "Busy" | The calendar was published without its details. Publish it again with all of them. |
| "macOS doesn't let Friday use the Mail app" | System Settings → Privacy & Security → Automation: turn on Mail under `fridayd`. Then refresh Mail. |
| "Mail didn't answer within … seconds" | Mail is busy, often just after it opens, or macOS is asking something on the Mac. Look there, and try again. |
| "Mail is closed, and Friday couldn't open it" | Open Mail yourself and try again. |
| "the account that Friday reads isn't in Mail any more" | It was removed or turned off in Mail → Settings → Accounts. Turn it on, or choose again: `friday integrations connect mail`. |
| An email is in Outlook on the web, and Friday can't find it in Mail | See whether the Mail app shows it: Friday has only what Mail has synced. Junk, trash and drafts are left out. |
| "`[integrations.mail]` has the name of an account Friday reads by herself" | Since Friday reads the Mail app, `mail` is taken. Give yours another name in `friday.toml`, and connect it again. |
| Friday says an email is hidden, and it isn't about signing in | It has words that sign-in emails use. Open it in Gmail: she shows the link. |
| Moodle's sign-in page doesn't end with a link | Sign in to Moodle in that browser first, then start again. If it says the service isn't available, UPR has turned off access for the mobile app. |
| An assignment is on Moodle but not on the board | Refresh Moodle. Only work with a due date, from 30 days back to 180 ahead, is copied. |
| Friday says web search has no key | Get a free one at [app.tavily.com](https://app.tavily.com), then `friday auth set tavily` or Settings → Keys. |
| "today's requests are used up for …" | Every model in the list has reached its daily limit. Add another with `friday settings set --fallback-models …`, or wait: Google starts again at midnight in California. [AI Studio](https://aistudio.google.com/rate-limit) shows your limits. |
| Web search says this month's searches are used up | Tavily's free allowance starts again on the 1st. Friday can still read pages whose address you give her. |
| Friday can't read a page that opens in your browser | Some sites refuse programs, and some build their text in the browser. PDFs aren't read either. |
| "macOS doesn't let Friday into …" for a backup | macOS protects iCloud Drive and some other folders. In System Settings → Privacy & Security → Files & Folders (or Full Disk Access), allow `fridayd`, or choose another folder: `friday backup on --folder ~/Documents/…`. A folder in your home that isn't Documents, Desktop or Downloads needs no permission. |
| "that isn't its passphrase, or the file is damaged" | A backup keeps the passphrase it was made with, also after you change it. |
| The cloud copy "has to wait" because Supabase can't be reached | Nothing is lost. Without internet that's normal. Otherwise look at [Supabase's status](https://status.supabase.com), or whether the project is paused. |
| "Supabase refused the sign-in of `friday_copy`" | The password in the connection isn't the one of the script. Make the script again, run it, and save the connection with that password. |
| "the project isn't set up for Friday" | The script didn't run in this project. `friday cloud script`, and run all of it in the SQL Editor. |
| "the server couldn't prove that it's Supabase's" | Something between you and Supabase answers in its place, such as a school's or company's network that reads along. Try another network. Nothing was sent. |
| The cloud copy is nearly full | Delete long chats that you don't need, or get a bigger plan and set `space_mb` in `friday.toml`. Postgres gives the room back after a while. |
| "couldn't listen on port 7433" for remote access | Another program has it. Choose one with `friday remote on --port 7434`, and publish that one instead. If you don't know that program, revoke your devices and pair them again: while Friday was off, it could have been given what they sign in with. |
| The phone says that it can't reach the Mac | Is the Mac awake, plugged in and logged in? Is Tailscale on in both? Then `friday status` on the Mac: remote access has to be on, with the address that the phone opens. |
| The phone gets no notifications | Settings on the phone says whether they're on. Turn them off and on again: one comes at once. If it doesn't, look in the iPhone's Settings → Notifications → Friday, and whether a Focus is on. An approval that's answered within 20 seconds sends none. |
| The phone says that it isn't paired any more | Its access was taken away, it wasn't used for 90 days, or a backup was restored. Pair it again. |
| "another computer has taken over, so Friday only reads here" | That's what happened, or this folder was copied from another computer. [Take over here](#take-over-on-another-computer), or use the other one. |
| `fridayd` doesn't start after a restore or a takeover | Its log says why. The backup is in `restoring` in the data folder, and the old files are there or in `before-restore-…` (or `before-takeover-…`). Starting it again goes on where it stopped. |
| "can't be reached, and neither can … on this computer" | There's no internet, and the local model's server isn't running. Start Ollama. |
| The local model "can't use tools" or "runs in Ollama's cloud" | Choose [another model](#a-local-model-for-when-the-internet-is-down): `friday settings set --provider ollama --model …`, and then set the usual provider again. |
| The local model forgets what you said, or ignores its tools | It probably has too little context: `ollama ps` shows how much. [Give it more](#a-local-model-for-when-the-internet-is-down). |
| `friday status` says that the usual model can't be reached, but there's internet | Ask something: a minute after the last failure, Friday tries it again. If it stays like this, the model's server is down. |
| qwen3 on Ollama takes minutes to answer | It's thinking silently. Set `reasoning_effort = "none"` for that provider. |
| A key in the shell profile isn't picked up by the service | launchd and systemd don't read your shell profile. Use `friday auth set` instead. |
