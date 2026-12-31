# 0041. Backups are ordinary encrypted files, and restoring happens before Friday starts

- **Status**: Accepted (Phase 10). Writing to iCloud Drive from the service hasn't been tried yet
- **Date**: 2026-12-31
- **Requirements**: FR-62, NFR-4, NFR-15, NFR-17

## Context

Everything Friday knows is in one file on one computer. Phase 10 adds ways to reach it, and Phase 11 moves it, so a
copy somewhere else has to come first. The copy leaves the computer, so nobody else may read it, and the user may need
it on a day when this computer, its keychain and this program are gone.

## Decision

**A backup is a `tar` archive encrypted with `age` under the user's passphrase.** Both are common formats, so it opens
without Friday: `age --decrypt FILE | tar -x`. `age` makes the key with scrypt, which is slow on purpose, and notices
any changed byte. Inside are a snapshot of the database, `notes.md`, `friday.toml` and a small description.

**The snapshot is one moment in time**, made with SQLite's online backup into memory. It's encrypted before anything is
written. The file is written under another name, read back, opened and compared, and only then gets its real name. So
the folder never has half a backup or an unencrypted one.

**The passphrase is typed twice and saved in the OS keychain**, by the client; the daemon only hears that something
changed. Both clients say that the user has to keep it somewhere else too, because losing the computer loses the
keychain. Friday can't recover it.

**Every night, or when the computer next wakes** (from 03:00, as the nightly review), to iCloud Drive → Friday on a Mac or
any folder the user chooses. The last 14 are kept, or as many as the user says. Only files with exactly Friday's kind
of name are ever deleted. Off until the user turns it on.

**Restoring happens between two runs of Friday.** The client opens the backup, checks the database from top to bottom, and
shows its date and how much is in it. After a yes, it puts the files ready in the data folder and tells `fridayd`, which
starts again and moves them in before opening anything. What was there is moved to `before-restore-<time>/`, never
deleted. Each step can be interrupted and finished later. It needs only the file and the passphrase.

**Both clients restore**, with the same checks.

**A backup leaves out** the keys and sign-ins, which never leave the keychain, and the fact that the plan is copied to
Google Calendar: an old plan would otherwise overwrite what's there now.

**Before a new Friday upgrades the database, it copies it** beside the original (`friday.db.before-N`), and keeps the last two.
They aren't encrypted, as the database beside them isn't either.

## Consequences

- Forgetting the passphrase loses the backups. That's the price of nobody else being able to read them.
- A backup takes a second or two of one processor core, and holds the database in memory twice.
- Restoring closes every connection, and stops an answer that's being written.
- macOS may refuse the iCloud folder to a program that launchd starts. Friday says so and the user chooses another
  folder, or allows it in System Settings.
- iCloud decides when it uploads. Friday knows that the file is in the folder, not that it's on Apple's servers.

## Alternatives considered

- **SQLCipher or an encrypted disk image**: tied to one library or one system.
- **Our own format on top of a cipher**: easy to get wrong, and nobody else could open it.
- **A key in the keychain instead of a passphrase**: useless on the day the computer is lost.
- **Replacing the database while Friday runs**: every open statement, and SQLite's own side files, would point at the old one.
- **Restoring only from the CLI**: the app shows and checks the same things, so there was no reason for an exemption.
