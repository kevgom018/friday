-- Schema version 14. Deleting the events of blocks that aren't planned any more
-- (docs/decisions/0038-friday-deletes-her-own-events.md).
-- Google gave Friday the event's id when she made it. Those from before count as hers.
ALTER TABLE block_copies ADD COLUMN ours INTEGER NOT NULL DEFAULT 0 CHECK (ours IN (0, 1));
UPDATE block_copies SET ours = 1 WHERE entry_id IS NOT NULL;
-- Why a retired one is still there: Google asks, the user kept it, or Google refused.
-- NULL: not tried yet, or it isn't retired.
ALTER TABLE block_copies ADD COLUMN removal TEXT CHECK (removal IN ('asks', 'kept', 'refused'));
