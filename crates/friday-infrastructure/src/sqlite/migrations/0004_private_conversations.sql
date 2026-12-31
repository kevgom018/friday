-- Schema version 4. The services whose private content is or was in a conversation, such as
-- `gmail, moodle` (docs/decisions/0023-private-conversations.md). Empty for the others.
ALTER TABLE conversations ADD COLUMN private_sources TEXT NOT NULL DEFAULT '';
