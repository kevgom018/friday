# 0048. Another computer takes over with the whole copy, and the old one only reads

- **Status**: Accepted (Phase 11)
- **Date**: 2027-01-01
- **Requirements**: FR-64, NFR-7, NFR-8, NFR-14, NFR-15, NFR-17

## Context

The [cloud copy](0047-an-encrypted-copy-in-supabase.md) has everything that another computer needs to go on. Two computers that both
write would each overwrite what the other one did, so only one may, and it can't depend on the old one being told: it may be asleep,
offline, stolen or broken.

## Decision

### Taking over

The user saves the connection on the new computer, sees when the copy last changed and how much is on each side, and says yes. Then, in this order:

1. **Download**: everything, as it is at one moment (one `REPEATABLE READ` transaction), into a new database beside this computer's own.
   It's made with the migrations that the copy's schema had.
2. **Check**: each record opens and has its own name, the [fingerprint](0047-an-encrypted-copy-in-supabase.md#how-its-encrypted) and the counts are those of the head, and all
   foreign keys fit. Then the newer migrations run. A copy from a newer Friday is refused before anything is downloaded (NFR-8).
3. **Set aside what was never sent from here**, if this computer was taken over from before. See below.
4. **Claim**: Postgres gives this computer a new random name and the next epoch. From that moment, it refuses every write of the one before. It's refused if
   anybody else took over since the user looked.
5. **Look once more.** The old computer wasn't stopped until the claim, so it may have sent something during the download. Then the copy is downloaded and checked again, and now
   nobody can write to it any more.
6. **Move in**, as in a [restore](0041-encrypted-backups.md): `fridayd` starts again and puts the files in place before it opens anything. What was here is in
   `before-takeover-…`.

Up to the claim, a failure changes nothing anywhere. After it, nothing has changed here either, and the copy is whole; only the old computer can't write any
more. The user takes over again. So there's no state in between that has to be remembered.

**Settings come along**, but not all: remote access is off, as after a restore, and `[cloud]` stays this computer's, since that's how it reached the copy.

**The passphrase.** If this computer's own doesn't open the copy, the user types the copy's. It waits in the keychain as `cloud-passphrase`, and becomes the
passphrase of the backups here when the takeover works. One copy and its computer have one passphrase.

**What has to be done again**: keys, sign-ins, pairing the phone, the account in the Mail app, and turning on the plan's copy in Google Calendar. All of it belongs to one
computer, and none of it is in the copy. Both clients say so at the end.

### The computer before it

It finds out at its next visit, from the server's answer. Then it's **read-only**, for three reasons at once:

- **In Postgres**, every write names the writer and the epoch. This one counts even if the old computer runs an old program, or a changed one.
- **In its own database**, a trigger on every copied table refuses changes. So the CLI without a daemon can't write either.
- **In the daemon**, `changes_something` in `permissions.rs` names every message that only the computer that writes may get. It covers what isn't a
  record, such as settings, and says why in words. The list has no default, so a new message doesn't compile until someone has decided.

**What runs by itself stops too**: imports, the nightly review, the plan's copy in Google Calendar, and the nightly backups, which would push out those of the other computer if both use
the same folder. They're started in one place, at the start of the daemon, and only if this computer may write. When it finds out while running, the daemon
starts again. Routines are only records until Phase 7; whatever runs them has to start in that place.

It still shows everything it has, and says in `friday status`, in the app and on the phone what happened.

**What it hadn't sent stays there**, and the user can see it: `friday cloud unsent`, or the list in the app. If this computer takes over again, its records are replaced by those of the copy, so those
changes are first written to `unsent-<time>.json` in the data folder, each with its whole content. Friday never deletes that file, and says where it is.

**Nothing is merged.** The user can read those changes and do them again by hand. Choosing for each of them is a [possible later step](../plan.md#11-the-cloud-copy).

**A cloned data folder** ends up in the same state, without anybody having taken over: the second computer notices that it's a copy, and has to take over to write.

**Without Supabase**, the old computer isn't stuck: restoring a backup makes it write again, and the cloud copy then waits for a decision.

## Consequences

- The user can change computers in minutes, and go back the same way.
- A takeover downloads the whole copy, sometimes twice. That counts toward Supabase's 5 GB a month.
- Until the old computer has internet again, it doesn't know, and keeps accepting changes. They're never lost, but they stay there.
- `before-takeover-…` and `unsent-….json` aren't encrypted, like the database itself.
- A new computer has nothing to compare the copy with. If somebody set the whole copy back to an earlier day, only the user can notice, by the time and the counts.

## Alternatives considered

- **Merging**, or "choose for each task": needs rules for every kind of record, and is easy to get wrong in silence. Left out for now.
- **Claiming first, then downloading**: then a wrong passphrase or a damaged copy would already have stopped the computer that works.
- **Asking the old computer to stop and waiting for it**: impossible if it's broken, which is the usual reason.
- **Only the check in Postgres**: then the old computer would go on collecting changes that can't go anywhere, and write to Google Calendar beside the new one.
- **A trigger that only warns**: the CLI writes without a daemon, and nobody would see it.
- **Restoring a backup on the new computer**: works, loses up to a day, and leaves two computers that both write.
