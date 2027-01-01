-- Schema version 19. The one account in the Mac's Mail app that the user lets Friday read
-- (docs/decisions/0046-mail-through-the-mac.md).
CREATE TABLE mail_account (
    integration TEXT PRIMARY KEY REFERENCES integrations (name) ON DELETE CASCADE,
    id          TEXT NOT NULL,              -- Mail's
    name        TEXT NOT NULL,              -- as it was when the user chose it
    is_outlook  INTEGER NOT NULL CHECK (is_outlook IN (0, 1))
);
