-- Schema version 15. Google's calendars are read through its server for AI agents, which doesn't say
-- which ones the user keeps visible. So they choose
-- (docs/decisions/0039-reading-google-calendar-over-mcp.md).
CREATE TABLE account_calendars (
    integration TEXT NOT NULL REFERENCES integrations (name) ON DELETE CASCADE,
    id          TEXT NOT NULL,              -- the account's
    place       INTEGER NOT NULL,           -- in the order that the account lists them
    name        TEXT NOT NULL,
    chosen      INTEGER NOT NULL CHECK (chosen IN (0, 1)),
    busy_only   INTEGER NOT NULL CHECK (busy_only IN (0, 1)),
    PRIMARY KEY (integration, id)
);
-- Events that the account has and doesn't let Friday read any more.
ALTER TABLE integrations ADD COLUMN held_back INTEGER NOT NULL DEFAULT 0;
-- The account's calendar that an imported event is in. NULL: nobody has said yet.
ALTER TABLE events ADD COLUMN calendar TEXT;
