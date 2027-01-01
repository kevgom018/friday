# 0046. Mail that Friday can't reach herself comes through Apple's Mail app

- **Status**: Accepted. Tried by the owner on a real UPR account, from the Mac and from the phone
- **Date**: 2027-01-01
- **Requirements**: FR-24, NFR-5, NFR-9, NFR-16, NFR-17

## Context

UPR's mail is in Microsoft 365. UPR doesn't let users approve Microsoft Graph, and doesn't forward mail to Gmail, so neither way in
[ADR 0028](0028-outlook-two-ways.md) works. The account does work in Apple's Mail app, added as Microsoft Exchange: the
university accepted Apple's client, and the user signed in there.

Mail still talks to Exchange Web Services, which Microsoft shuts down on April 1, 2027.
[Apple says](https://support.apple.com/en-us/149092) that a future update to macOS 27 moves Mail to Graph, without a date. Until then,
an organization's administrators have to keep the old service on for Apple's client, so it can stop sooner.

Programs can ask Mail for what it has with Apple events (AppleScript). macOS asks the user first, once for each pair of programs.

## Decision

**A fourth account, `mail`, "Mail on this Mac".** It's a `Mailbox` like the others, in `accounts/mac_mail/`, served by
`fridayd serve-account mail`. Friday asks the Mail app. She doesn't talk to Exchange or read Mail's files, so what Mail uses
underneath, and Apple's change to Graph, aren't her business. It's offered where there is a Mail app: on a Mac.

**The user chooses one account, and Friday reads no other.** To show the choice she lists the accounts' names. After that every question
goes to the chosen account by its id. The id, the name and the user's answer to the next point are in the table `mail_account`.

**The user says whether it's their Outlook mail.** Then `outlook` means it when somebody searches, and the calendar link goes on as it was.
Mail calls an Exchange account `unknown`, which is only good for a first guess.

**It only reads.** The script (`mail.applescript`) has no command that sends, moves, deletes or marks, and a test looks at each command and
`set` in it. What somebody looks for never becomes part of the script, and isn't an argument either: Friday compares the words herself. Ids, numbers and
a folder's name go as arguments.

**Headers first, texts later.** Dates, senders, subjects and whether they're read come in one question per list and folder, for up to 1,000
of the newest in each folder except junk, trash and drafts. Texts are slow, so Friday asks only for those she shows, and to look for
words, newest first, for as long as there's time. When she couldn't look through everything, she says so.

**Mail is asked only when the user asks.** Nothing is copied, so there's no timer, and starting Friday doesn't look either. If Mail is
closed, it's opened in the background, hidden, and stays open; the answer says that the newest emails may be missing.

**Every wait ends**: 50 seconds for a question and 120 for the list of accounts, when macOS may be asking. Each thing that goes wrong has a
message that says what to do. macOS's own messages can have names of accounts in them, so only their number is used.

**From the phone**, one can search it, as with any account. Listing Mail's accounts and choosing one is only for the computer.

## What was measured

On macOS 27.3. The permission, with a scratch program signed as in [ADR 0045](0045-signed-programs-on-macos.md), started by launchd, whose child
process asked a scratch app:

| Case | Result |
| --- | --- |
| The first question | macOS asked once, and the child waited until the user allowed it |
| The same after a changed and newly signed build | Allowed, without a question, in 0.1 s |
| An argument with quotes and `&` | Arrived unchanged |
| An app that doesn't answer, with a limit of 3 s | Gave up after 3.9 s |
| Asking macOS beforehand whether it's allowed | No limit of its own: it waited until the app went on. Not used |
| Asking whether a closed app is running | Doesn't open it |

Mail, with the user's Exchange account (27 folders, 290 emails, 4 of them in the inbox):

| Question | Time |
| --- | --- |
| The accounts | 0.2–0.3 s |
| Dates, senders or subjects of one folder | 0.2–0.3 s each |
| Counting all folders | 0.4 s |
| The text of one email | about 0.35 s |
| Mail's own search in the texts of 90 days | 0.3 s |

Then the owner tried the finished reader on the same account, with Friday installed, and all of it worked:

- `fridayd check-mail`, which prints only numbers ([how](../operations.md#connect-mail-on-this-mac)). An unread email stayed unread after
  Friday read it.
- Connecting the account, with macOS's question, and "search my Outlook email", also with Mail closed.
- The same search from the paired phone.

Not tried: a folder with thousands of emails, and whether the permission outlives an update of the installed Friday. It did with the scratch
program.

## Consequences

- UPR's mail works without the university's approval of Friday, for as long as it works in Mail.
- It needs the Mac: on, awake, with Mail set up. Friday on Linux can't offer it.
- Mail has what it has synced. An account set to keep only some months on the Mac has no more than that here.
- Friday can control Mail as far as macOS is concerned: its permission has no "only read". Reading only is a promise of our script, and the test
  guards it.
- Looking for words in old mail is slow, and may stop before the end. Dates or a sender make it faster.
- The emails have no link, since Mail's `message:` links only open on that Mac.
- Once Mail is opened, it stays open.
- `mail` can't be the name of an integration in `friday.toml` any more.

## Alternatives considered

- **Exchange Web Services or IMAP directly**: a client of our own that UPR hasn't approved, and a service with three months to live.
- **Mail's files on disk**: needs Full Disk Access, which opens everything, and a format that Apple changes without saying.
- **Microsoft's Outlook app for the Mac**: another program to install and sign in to, when the account already works in Mail. Not tried.
- **Mail's own search for words** (`whose content contains`): fast where it was measured, but it gives nothing at all when time runs out, and
  Friday's other searches don't mind accents.
- **Pretending that it's the `outlook` account**: then the calendar link would have to go, or one account would have two sign-ins.
- **Copying the mail** to Friday's database: [ADR 0027](0027-mail-hides-sign-ins.md) keeps it out.
