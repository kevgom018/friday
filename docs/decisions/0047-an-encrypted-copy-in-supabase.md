# 0047. SQLite stays the main copy, and Supabase gets an encrypted one

- **Status**: Accepted (Phase 11); supersedes [0015](0015-supabase-postgres-storage.md)
- **Date**: 2027-01-01
- **Requirements**: FR-63, FR-64, NFR-1, NFR-4, NFR-5, NFR-7, NFR-8, NFR-15, NFR-17

## Context

[ADR 0015](0015-supabase-postgres-storage.md) wanted to move Friday's records to Supabase Postgres, so that they outlive the
computer. Nothing of it was built. It had three costs that the owner doesn't want to pay: without internet Friday would have
no memory, every read would wait for the network, and Supabase could read everything.

What's wanted is the other half: nothing is lost with the computer, and another computer can go on. Nightly backups
([ADR 0041](0041-encrypted-backups.md)) lose up to a day, and have to be carried over by hand.

What Supabase's documentation said on 2027-01-01:

| | Free plan | Where |
| --- | --- | --- |
| Space | 500 MB for each project's database; an empty one takes 40 to 60 MB. Over it, Supabase first writes an email, then may restrict the project | [billing](https://supabase.com/docs/guides/platform/billing-on-supabase), [database size](https://supabase.com/docs/guides/platform/database-size) |
| Disk | At 95 % full the database only reads | [database size](https://supabase.com/docs/guides/platform/database-size) |
| Traffic out | 5 GB a month | [egress](https://supabase.com/docs/guides/platform/manage-your-usage/egress) |
| Pausing | After 7 days with little activity, with an email before. A few requests a day are usually enough. A paused project can be resumed for a year | [pausing](https://supabase.com/docs/guides/platform/free-project-pausing), [its FAQ](https://supabase.com/kb/faqs/platform/free-project-pausing) |
| Without IPv6 | The direct connection needs IPv6. The *session pooler*, on port 5432, has IPv4 | [connecting](https://supabase.com/docs/guides/database/connecting-to-postgres) |
| TLS | Supabase signs with an authority of its own, whose certificate a client has to have to check the server | [TLS](https://supabase.com/docs/guides/platform/ssl-enforcement) |
| Backups | None | [billing](https://supabase.com/docs/guides/platform/billing-on-supabase) |

## Decision

**SQLite on this computer stays the main copy.** Friday reads and writes only there, as in [ADR 0008](0008-sqlite-local-storage.md),
so she works the same without internet. The **cloud copy** is written in the background, and read only to check it or to
[take over](0048-taking-over-on-another-computer.md). It's off until the user turns it on. Backups stay as they are.

### What is sent

**Triggers note each change in the transaction that makes it.** Three on every copied table write the record's table and key to
`cloud_outbox`, so a crash can't keep one without the other, and nobody can forget: the CLI on its own, a cascade and a
migration pass the same triggers. What's in the record is read when it's sent. A record that changed five times offline is sent
once, as it is then, and one that no longer exists is deleted there. While the copy is off, a trigger only looks at one row.

**Every table is either copied or kept on purpose**, in the two lists of `sqlite/cloud.rs`. A test fails for a table that's in neither,
for a copied table that lost a trigger in a migration, and for an `INSERT OR REPLACE` into one, which would delete a row
without its delete trigger.

| Copied | Stays here |
| --- | --- |
| Conversations, messages, goals, tasks, events, routines, blocks, proposals, `plan_review`, `plan_known`, the whole audit log | `mail_account`: an account in this computer's Mail app |
| Integrations and their calendars, without how reading them went from here, and without Mail | `devices`, `push_subscriptions`: a phone is paired with one computer |
| `notes.md` and `friday.toml`, compared by content | `plan_calendar`, `block_copies`: only one computer may write to Google Calendar |
| | `backup_state`, and the tables of the copy itself |

Keys and sign-ins never leave the keychain.

**Changes go in numbered batches**, each in one Postgres transaction. Before a batch is sent, it's saved in SQLite exactly as it will be
sent, with a random **token**, and it stays the same until it has arrived. Postgres accepts a batch only on top of the one whose
token the sender names as the last:

| Postgres has the token of | It means | So |
| --- | --- | --- |
| the last batch that arrived | The new one hasn't | It's written |
| this batch | It arrived, and the answer was lost | Nothing is written again, and Friday goes on |
| neither | Somebody else wrote, or it was set back | It's refused |

So stopping at any moment, and sending twice, change nothing.

**One computer writes at a time.** Postgres has the writer's random name and an **epoch**, which goes up with each takeover. Every write
names both, and Postgres compares them while it holds the row, so it isn't up to the old computer to stop.

**A cloned data folder is noticed.** Migration Assistant or a disk copy gives two computers the same name, epoch and token. Two things
tell them apart. Friday saves a hash of the computer's hardware id and of the number that the disk gave to the file `friday.db`. A copy of the
file is another file, so a clone sees at once that it's in the wrong place, sends nothing, and only reads until it takes over.
If the system doesn't give the hardware id, Friday doesn't guess: nothing is sent, and she asks for it again later.
If that were ever the same for both, the tokens decide: the first to write moves the token on, and the second is refused, because the
token is neither its last one nor the one it's sending. That token is new and random for each batch, so nobody takes another's batch for
their own.

### How it's encrypted

With [age](https://age-encryption.org) for the key and XChaCha20-Poly1305 (the RustCrypto crate `chacha20poly1305`) for the records. Both are well known;
what's ours is only what goes in.

- **The data key** is 32 random bytes, made when the copy is turned on, and kept in the keychain. Beside the records there's a copy of it that's
  encrypted with the **passphrase of the backups**, with `age` and its slow step (scrypt). That step runs when the passphrase is chosen or
  changed and when a computer takes over, never for a record. Changing the passphrase encrypts only the key again. Somebody who had the
  old passphrase *and* the old encrypted key could still open the copy; `friday cloud replace` makes a new key and sends everything again.
- **Three keys** come from it with HKDF-SHA256, with the copy's id as the salt: for records, for names, and for the head. So a second copy
  has other keys.
- **A record's name** in Postgres is HMAC-SHA256 of its table and its primary key. Nobody without the key can tell which table it's from, or whether
  a record with some id exists.
- **A record** is JSON with its table, key and columns, filled up to a multiple of 256 bytes, and encrypted with a new random nonce of 24
  bytes.

**What a record is tied to.** The cipher also authenticates data that isn't stored with the record: the copy's id, the record's name, and the
number of the batch that it was sent in. It opens only with exactly those. A changed byte, the contents of another record, a record
of another copy, and an older version under a newer number all fail to open. Inside, its table and key have to give its name again.

**The fingerprint.** An older version together with its own older number would still open, and a missing record leaves nothing to
open. So each batch also brings a new **head**, encrypted with its own key and tied to the copy's id and the batch's number. It has the batch's number and
token, the writer, the time, the version of the schema, how many records of each kind there are, and the fingerprint of all of them:

```
SHA-256( "friday-fingerprint-1" ‖ copy id ‖ for each record, in the order of their names:
         name (32 bytes) ‖ number (8 bytes, big-endian) ‖ SHA-256(the record as stored) (32 bytes) )
```

It's made like this:

1. `cloud_sent` has those three things for each record in the copy. When a batch is put together, its records are added, replaced or removed there.
2. The fingerprint is computed from the whole table, in the order of the names, and goes into the head.
3. All of it is saved in one SQLite transaction with the batch. Postgres gets the records and the head in one transaction too. So the two
   always belong together, in both places.

That reads the whole table each time, about 70 bytes for each record: a few milliseconds for a hundred thousand of them, and only when something changed.

Whoever downloads the copy opens the head, computes the same from what arrived, and compares. Any record that's missing, added, changed, swapped or replaced
by an older version gives another fingerprint, or fewer records, and the whole download is refused.

### What others could see and do

Somebody with **full access to the database**, which Supabase has, sees:

- how many records there are, the size of each to the next 256 bytes, and which batch each was last sent in
- when a batch arrives, how big it is, and which records change again and again; so also when the user is active
- that it's Friday, the version of the format, which computer writes (a random name) and how often one took over
- the address that the computer connects from

And they could still:

- **delete it, or stop answering.** It's a copy: this computer has everything, and so do the backups.
- **set the whole copy back** to an earlier moment, with its head, records and key of then. Everything fits together, so it opens. The
  computer that writes notices at its next visit, since it knows the last number and token. *A new computer can't*: it has nothing to compare with. So taking over
  shows the time of the last change and how many chats there are, and the user has to look.
- **set back or change single records** while the newest head stays. The fingerprint doesn't fit then, so a download is refused, and
  `friday cloud check` says so. Between checks, the computer that writes doesn't notice: it compares the number and the token each time, and
  not every record.
- **bring deleted records back in that way**, or keep what was deleted. Deleting removes the row at once, but Postgres keeps the encrypted bytes until it
  cleans up, and Supabase may have copies of its own disks.
- **pretend that another computer took over**, which makes this one read-only until it takes over again.
- **try passphrases** against the encrypted key, as with a stolen backup. The slow step makes each try expensive. A short or common passphrase
  is still a bad one.
- **ask this computer for a lot of work**, by naming a harder slow step for the key. Friday refuses more than 1 GB of memory.

They can't read a record, change one, make one, leave one out of a download, or mix two moments, without being noticed.

Somebody with only the **connection string** reaches eight functions, and no table: look at the copy, take over, begin a copy, send a batch,
finish a copy, read a page of records, change the encrypted key, and erase. They could read the encrypted records, and as above delete or take over. Somebody with the project's **public API keys** reaches nothing.

### In Postgres

**One table of encrypted records**, not a table for each of Friday's. Postgres can't use the columns, since it can't read them, and a second
set of migrations would only be another thing to get wrong. Each record says which columns it has, and the head says which version
of the schema. Taking over makes a database of that version and lets the usual migrations do the rest. A newer version is refused (NFR-8).

**Everything is in a schema of its own, `friday`**, which Supabase's API doesn't offer. Row-level security is on, without a policy. The role `friday_copy` may
log in and run Friday's functions, nothing else. They run with the rights of their owner (`SECURITY DEFINER`), each with a fixed `search_path`, and the right
to run them is taken from `PUBLIC`, `anon`, `authenticated` and `service_role`: Postgres lets everybody run a new function otherwise.

**The user runs the script themselves**, in Supabase's SQL editor. `friday cloud script` prints it, and the app shows it. It has the role's password only as a SCRAM verifier,
from which the password can't be read.

**Only the daemon connects**, through the session pooler, and only over TLS that checks the server's certificate and its name against Supabase's own authority. There's no setting to skip that.
The connection string is in the keychain as `supabase`. Nothing logs it, and errors leave it out.

**A new copy is filled beside the old one** for a new key, after an update of Friday that changes the schema, and when the user replaces the copy. It takes the old one's place when
it's complete. If there isn't room for both, Friday asks.

### When it can't go on

Changes wait in SQLite, and Friday works as always. `friday status` and the app say calmly what's wrong: no connection, paused, full, or refused. There's a
word of warning at 300 and 400 MB. At 475 MB Friday only sends deletions, so that Supabase never has to stop the project.

**After a backup is restored, nothing is sent until the user decides**, since the copy may be newer: replace the copy with what's here, go back to what the copy has, or turn it off. A
backup doesn't have the state of the copy for that reason, and one from before the copy was turned on is treated the same. The same question comes when the copy is turned on and there's one already, and when the copy was set back.

## Consequences

- Losing the computer loses what hadn't been sent yet, usually seconds.
- Nobody can look at the records on Supabase's site. Without the passphrase, the copy is lost.
- Each change is written twice more in SQLite, in the outbox and the batch. That isn't noticeable at one user's pace.
- `cloud_sent` takes about 200 bytes on this computer for each record.
- A schema change means sending everything again once.
- The space counts twice while a new copy is filled.
- New crates talk to Postgres and encrypt ([technology.md](../technology.md)).

## Alternatives considered

- **Supabase as the main store** ([ADR 0015](0015-supabase-postgres-storage.md)): doesn't work offline, and Supabase reads everything.
- **The same tables in Postgres, with only the texts encrypted**: shows what's linked to what, dates and statuses, and needs a second set of migrations. Being able to search there isn't needed.
- **Uploading the whole database file, encrypted**, to Supabase's storage: simple, and megabytes for each message. Once a day, it's what the backups already do.
- **SQLite's session extension, or its log (Litestream)**: changes that depend on the exact file before them, so a deleted record lives on in the older ones.
- **A list of changes that is replayed**: keeps every old version, which deleting has to remove.
- **Noting changes in the repositories' code instead of triggers**: each new method could forget, and a cascade has no method.
- **Only a hardware id to notice a clone**: two folders on one computer have the same.
- **A Merkle tree for the fingerprint**: updates faster, and is more to get wrong. Hashing a few megabytes is fast enough.
- **A passphrase of its own for the copy**: a second one to lose, for the same records as the backups have.
