# 0027. Mail is read when asked, and sign-in codes are hidden

- **Status**: Accepted (Phase 4)
- **Date**: 2026-12-30
- **Requirements**: FR-24, NFR-4, NFR-5

## Context

A mailbox opens the user's other accounts: it receives sign-in codes, password resets and
sign-in links. The owner keeps the free tier of Gemini, whose content Google may use, on the
condition that credentials never leave. Later, Friday will also read mail on a schedule.

## Decision

- **Hidden when it's made.** `Email::new` (`friday-domain/src/mail.rs`) is the only way to have an
  email in Friday, and it hides the subject and text of any that looks like a sign-in code, a
  password reset or a sign-in link, in English and Spanish. Who sent it and when stay visible.
- **Addresses are cut** in every other email: what follows `?` or `#`, and long random parts.
- **Read, not stored.** Mail is read when a request is about it. The database never has it, except
  in the conversation where it was asked for. The audit log says how many emails were read.
- **A use case of its own** (`MailService`), which knows nothing of chats. Two tools,
  `search_mail` and `read_mail`, cover every account.

## Consequences

- No model, log or later feature can receive a code, because there's nothing to forget to call.
- The rule is a list of phrases and a pattern for codes. It can miss one that's worded in another
  way or language, and it sometimes hides an innocent email. Friday then says to open it in the
  mail app.
- Friday can't open a link from an email as it was sent; the user can, from the email.
- What the mail says is still private content, so [ADR 0023](0023-private-conversations.md) applies.

## Alternatives considered

- **Asking the model not to repeat codes**: it would already have them.
- **Letting a model decide what to hide**: the same problem.
- **Copying mail to the database** to search it offline: a second mailbox to protect.
