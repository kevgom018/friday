# 0045. On macOS the installer signs Friday with the user's own certificate

- **Status**: Accepted. Tried with made-up programs and keychain entries, not yet with an update of Friday herself
- **Date**: 2027-01-01
- **Requirements**: NFR-5

## Context

Each keychain entry has a list of the programs that may read it ([ADR 0005](0005-secrets-in-os-keychain.md)). macOS knows a program
without a signature by the hash of its contents, so every build is a stranger: after each update it asked for the user's password
once for every key, about seven times. Until they answer, the model and the connections don't work.

macOS makes two checks. The entry's list names programs by their *designated requirement*, a rule that a program's signature has to
match. Its *partition list* names who made them: a team with a certificate from Apple, or else the hash of one build. Both have
to outlive an update. A certificate that somebody makes for themselves only helps with the first.

## Decision

**`scripts/install.sh` signs `friday`, `fridayd` and the app** with a certificate from Apple that it finds on the Mac. The "Apple Development"
one that anybody gets in Xcode with a free Apple Account is enough. [scripts/signing.sh](../../scripts/signing.sh) does it.

**The rule names an identifier and the team, not the certificate**: `dev.friday.cli`, `dev.friday.fridayd` or `dev.friday.desktop`, signed by
that team with a certificate from Apple. So a renewed certificate of the same team counts as the same. The identifiers never change.

**Signed before it's in its place.** launchd may start `fridayd` again at any moment. Programs are finished in `target/install` and then moved
in one step, so an unsigned one never runs in between.

**A problem never stops an install or a start.** Without a certificate, as on Linux, in CI or on another Mac, or if signing fails, Friday is
installed as before, and on macOS the installer says what that means.

**Nothing about the user is in the repository or printed.** With certificates of several teams, the installer takes the team that signed the
installed `fridayd`, or asks. `FRIDAY_SIGN_WITH` is the start of a certificate's SHA-1, or `none`.

**`fridayd` reads each secret once** and keeps it in memory until it changes. Before, it read a sign-in again at each renewal, every hour, and
the models' keys with every change of the settings. It keeps a refusal too, so **Deny** is one question and not one every hour. A program that changes a
secret says which one (`reload_credentials` with a `name`), and only that one is read again.

## What was measured

On macOS 27.3 with a free team's certificate, `keyring` 3.6.3, and made-up entries. "Quietly" means with the dialogs turned off, so a read that
needed one would have failed.

| Case | Result |
| --- | --- |
| A signed program reads and changes its entry after a rebuild with a change | Quietly |
| The same without a signature | macOS asks |
| A signed program reads an entry that another program of the same team made | macOS asks, once |
| The same program after **Always Allow** and a rebuild | Quietly, also for an entry that an unsigned program had made |
| The unsigned program that made that entry, after the signed one was allowed and wrote it | macOS asks: only the team is on the partition list now |
| Signing with a certificate that has expired | `codesign` refuses |
| Listing iCloud Drive from a launchd service, after a rebuild | Allowed, with a signature and also without one |

Not measured: a renewed certificate, and a program whose certificate expired after it was signed. Apple's published source for the keychain looks
at the team and not at the date, so both should go on working.

## Consequences

- The first signed install asks once more for each key. Later ones shouldn't.
- Each program has approvals of its own: the app or `friday` may ask the first time that it needs an entry that `fridayd` made.
- The certificate lasts a year. After that Friday keeps running, but an update can't be signed until there's a new one, and macOS asks as
  before. The installer warns in the last 30 days. A certificate of another team means one more round of questions, and so does
  going from signed to unsigned programs or back, because the one that writes an entry can shut the other out.
- The certificate is inside the signed programs, with the user's name and email. They're made on this Mac for this Mac: don't give them to others.
- Anything that the team signs with one of these identifiers can read the keys that were allowed. Whoever can use the certificate's private key could do that, so it
  matters as much as the keys do. It's in the login keychain too.
- Secrets that `fridayd` has read stay in its memory while it runs. The ones in use already did.
- Programs from `cargo run` aren't signed. Use them with `FRIDAY_DATA_DIR`, which has entries of its own: one that writes a real entry
  could make macOS ask the installed Friday again.

## Alternatives considered

- **One entry for all keys**: one question per update instead of seven, but never none. Three programs would write the same entry, and one
  approval would give all of them.
- **A certificate that the user makes**: macOS gives its programs no team, so it would ask after each update.
- **Opening the entries to every program, a helper that hands out keys, or a file**: then any program could read them.
- **A paid Developer ID**: works the same way here (the installer takes it), and is only needed to give Friday to others.
