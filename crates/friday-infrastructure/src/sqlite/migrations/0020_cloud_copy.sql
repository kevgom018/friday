-- Schema version 20. The encrypted copy in the cloud, and what still has to be sent to it
-- (docs/decisions/0047-an-encrypted-copy-in-supabase.md).

-- How the copy is doing. One row.
CREATE TABLE cloud_copy (
    only            INTEGER PRIMARY KEY CHECK (only = 1),
    -- asks: nothing is sent until the user decides, such as after restoring a backup.
    -- taken: another computer has taken over, and these records can only be read.
    state           TEXT NOT NULL DEFAULT 'off' CHECK (state IN ('off', 'on', 'asks', 'taken')),
    why             TEXT,                       -- it asks, or is taken
    since           TEXT,
    copy            TEXT,                       -- the id of the one that changes go to
    is_whole        INTEGER NOT NULL DEFAULT 0, -- everything arrived once; until then, the one before it counts
    schema          INTEGER,                    -- the version of this database that its records are in
    writer          TEXT,                       -- what this computer is called there, at random
    epoch           INTEGER,                    -- goes up each time that a computer takes over
    place           TEXT,                       -- a hash of this computer and this file, to notice a clone
    number          INTEGER NOT NULL DEFAULT 0, -- of the last batch that arrived
    token           TEXT,                       -- and its random id
    next_token      TEXT,                       -- of the batch in cloud_batch, if there's one
    next_head       BLOB,
    wrapped_key     BLOB,                       -- opens with the passphrase
    passphrase_mark BLOB,                       -- tells whether that's still the passphrase of today
    arrived_at      TEXT,                       -- when nothing was left to send
    looked_at       TEXT,
    bytes           INTEGER,                    -- what the database there takes up
    problem         TEXT,                       -- JSON: the kind, and what to tell the user
    set_aside       TEXT                        -- the file with what was never sent from here
);
INSERT INTO cloud_copy (only) VALUES (1);

-- Records that changed and haven't been sent. The triggers below write it, in the transaction of
-- the change itself. It says which, not how: that's read when it's sent.
CREATE TABLE cloud_outbox (
    change INTEGER PRIMARY KEY AUTOINCREMENT,
    kind   TEXT NOT NULL,                       -- the table
    key    TEXT NOT NULL,                       -- JSON array: its primary key
    UNIQUE (kind, key)
);

-- The batch that's on its way, as it's sent. It stays the same until it has arrived.
CREATE TABLE cloud_batch (
    name   BLOB PRIMARY KEY,                    -- what the record is called there
    kind   TEXT NOT NULL,
    key    TEXT NOT NULL,
    sealed BLOB                                 -- missing: it's deleted there
) WITHOUT ROWID;

-- What the copy has, once the batch has arrived.
CREATE TABLE cloud_sent (
    name    BLOB PRIMARY KEY,
    kind    TEXT NOT NULL,
    key     TEXT NOT NULL,
    number  INTEGER NOT NULL,                   -- of the batch that it was last sent in
    content BLOB NOT NULL,                      -- SHA-256 of what's in it, to not send the same again
    sealed  BLOB NOT NULL,                      -- SHA-256 of it as it's there
    bytes   INTEGER NOT NULL,
    UNIQUE (kind, key)
) WITHOUT ROWID;

-- Every change to a copied table passes here, so this is what makes them read-only.
CREATE TRIGGER cloud_read_only BEFORE INSERT ON cloud_outbox
WHEN (SELECT state FROM cloud_copy) = 'taken'
BEGIN
    SELECT RAISE(ABORT, 'another computer has taken over, so Friday only reads here; see `friday cloud`');
END;

-- One for each way to change each copied table. They're listed in sqlite/cloud.rs, and its tests check these.
CREATE TRIGGER cloud_conversations_insert AFTER INSERT ON conversations
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'conversations' AND key IN (json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'conversations', json_array(NEW.id);
END;
CREATE TRIGGER cloud_conversations_update AFTER UPDATE ON conversations
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'conversations' AND key IN (json_array(OLD.id), json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'conversations', json_array(OLD.id) UNION SELECT 'conversations', json_array(NEW.id);
END;
CREATE TRIGGER cloud_conversations_delete AFTER DELETE ON conversations
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'conversations' AND key IN (json_array(OLD.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'conversations', json_array(OLD.id);
END;
CREATE TRIGGER cloud_messages_insert AFTER INSERT ON messages
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'messages' AND key IN (json_array(NEW.conversation_id, NEW.seq));
    INSERT INTO cloud_outbox (kind, key) SELECT 'messages', json_array(NEW.conversation_id, NEW.seq);
END;
CREATE TRIGGER cloud_messages_update AFTER UPDATE ON messages
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'messages' AND key IN (json_array(OLD.conversation_id, OLD.seq), json_array(NEW.conversation_id, NEW.seq));
    INSERT INTO cloud_outbox (kind, key) SELECT 'messages', json_array(OLD.conversation_id, OLD.seq) UNION SELECT 'messages', json_array(NEW.conversation_id, NEW.seq);
END;
CREATE TRIGGER cloud_messages_delete AFTER DELETE ON messages
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'messages' AND key IN (json_array(OLD.conversation_id, OLD.seq));
    INSERT INTO cloud_outbox (kind, key) SELECT 'messages', json_array(OLD.conversation_id, OLD.seq);
END;
CREATE TRIGGER cloud_goals_insert AFTER INSERT ON goals
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'goals' AND key IN (json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'goals', json_array(NEW.id);
END;
CREATE TRIGGER cloud_goals_update AFTER UPDATE ON goals
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'goals' AND key IN (json_array(OLD.id), json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'goals', json_array(OLD.id) UNION SELECT 'goals', json_array(NEW.id);
END;
CREATE TRIGGER cloud_goals_delete AFTER DELETE ON goals
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'goals' AND key IN (json_array(OLD.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'goals', json_array(OLD.id);
END;
CREATE TRIGGER cloud_tasks_insert AFTER INSERT ON tasks
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'tasks' AND key IN (json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'tasks', json_array(NEW.id);
END;
CREATE TRIGGER cloud_tasks_update AFTER UPDATE ON tasks
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'tasks' AND key IN (json_array(OLD.id), json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'tasks', json_array(OLD.id) UNION SELECT 'tasks', json_array(NEW.id);
END;
CREATE TRIGGER cloud_tasks_delete AFTER DELETE ON tasks
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'tasks' AND key IN (json_array(OLD.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'tasks', json_array(OLD.id);
END;
CREATE TRIGGER cloud_events_insert AFTER INSERT ON events
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'events' AND key IN (json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'events', json_array(NEW.id);
END;
CREATE TRIGGER cloud_events_update AFTER UPDATE ON events
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'events' AND key IN (json_array(OLD.id), json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'events', json_array(OLD.id) UNION SELECT 'events', json_array(NEW.id);
END;
CREATE TRIGGER cloud_events_delete AFTER DELETE ON events
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'events' AND key IN (json_array(OLD.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'events', json_array(OLD.id);
END;
CREATE TRIGGER cloud_routines_insert AFTER INSERT ON routines
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'routines' AND key IN (json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'routines', json_array(NEW.id);
END;
CREATE TRIGGER cloud_routines_update AFTER UPDATE ON routines
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'routines' AND key IN (json_array(OLD.id), json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'routines', json_array(OLD.id) UNION SELECT 'routines', json_array(NEW.id);
END;
CREATE TRIGGER cloud_routines_delete AFTER DELETE ON routines
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'routines' AND key IN (json_array(OLD.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'routines', json_array(OLD.id);
END;
CREATE TRIGGER cloud_blocks_insert AFTER INSERT ON blocks
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'blocks' AND key IN (json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'blocks', json_array(NEW.id);
END;
CREATE TRIGGER cloud_blocks_update AFTER UPDATE ON blocks
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'blocks' AND key IN (json_array(OLD.id), json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'blocks', json_array(OLD.id) UNION SELECT 'blocks', json_array(NEW.id);
END;
CREATE TRIGGER cloud_blocks_delete AFTER DELETE ON blocks
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'blocks' AND key IN (json_array(OLD.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'blocks', json_array(OLD.id);
END;
CREATE TRIGGER cloud_proposals_insert AFTER INSERT ON proposals
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'proposals' AND key IN (json_array(NEW.number));
    INSERT INTO cloud_outbox (kind, key) SELECT 'proposals', json_array(NEW.number);
END;
CREATE TRIGGER cloud_proposals_update AFTER UPDATE ON proposals
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'proposals' AND key IN (json_array(OLD.number), json_array(NEW.number));
    INSERT INTO cloud_outbox (kind, key) SELECT 'proposals', json_array(OLD.number) UNION SELECT 'proposals', json_array(NEW.number);
END;
CREATE TRIGGER cloud_proposals_delete AFTER DELETE ON proposals
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'proposals' AND key IN (json_array(OLD.number));
    INSERT INTO cloud_outbox (kind, key) SELECT 'proposals', json_array(OLD.number);
END;
CREATE TRIGGER cloud_plan_review_insert AFTER INSERT ON plan_review
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'plan_review' AND key IN (json_array(NEW.only));
    INSERT INTO cloud_outbox (kind, key) SELECT 'plan_review', json_array(NEW.only);
END;
CREATE TRIGGER cloud_plan_review_update AFTER UPDATE ON plan_review
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'plan_review' AND key IN (json_array(OLD.only), json_array(NEW.only));
    INSERT INTO cloud_outbox (kind, key) SELECT 'plan_review', json_array(OLD.only) UNION SELECT 'plan_review', json_array(NEW.only);
END;
CREATE TRIGGER cloud_plan_review_delete AFTER DELETE ON plan_review
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'plan_review' AND key IN (json_array(OLD.only));
    INSERT INTO cloud_outbox (kind, key) SELECT 'plan_review', json_array(OLD.only);
END;
CREATE TRIGGER cloud_plan_known_insert AFTER INSERT ON plan_known
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'plan_known' AND key IN (json_array(NEW.item));
    INSERT INTO cloud_outbox (kind, key) SELECT 'plan_known', json_array(NEW.item);
END;
CREATE TRIGGER cloud_plan_known_update AFTER UPDATE ON plan_known
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'plan_known' AND key IN (json_array(OLD.item), json_array(NEW.item));
    INSERT INTO cloud_outbox (kind, key) SELECT 'plan_known', json_array(OLD.item) UNION SELECT 'plan_known', json_array(NEW.item);
END;
CREATE TRIGGER cloud_plan_known_delete AFTER DELETE ON plan_known
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'plan_known' AND key IN (json_array(OLD.item));
    INSERT INTO cloud_outbox (kind, key) SELECT 'plan_known', json_array(OLD.item);
END;
CREATE TRIGGER cloud_audit_log_insert AFTER INSERT ON audit_log
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'audit_log' AND key IN (json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'audit_log', json_array(NEW.id);
END;
CREATE TRIGGER cloud_audit_log_update AFTER UPDATE ON audit_log
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'audit_log' AND key IN (json_array(OLD.id), json_array(NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'audit_log', json_array(OLD.id) UNION SELECT 'audit_log', json_array(NEW.id);
END;
CREATE TRIGGER cloud_audit_log_delete AFTER DELETE ON audit_log
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'audit_log' AND key IN (json_array(OLD.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'audit_log', json_array(OLD.id);
END;
CREATE TRIGGER cloud_integrations_insert AFTER INSERT ON integrations
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken') AND NEW.name <> 'mail'
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'integrations' AND key IN (json_array(NEW.name));
    INSERT INTO cloud_outbox (kind, key) SELECT 'integrations', json_array(NEW.name);
END;
CREATE TRIGGER cloud_integrations_update AFTER UPDATE ON integrations
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken') AND NEW.name <> 'mail'
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'integrations' AND key IN (json_array(OLD.name), json_array(NEW.name));
    INSERT INTO cloud_outbox (kind, key) SELECT 'integrations', json_array(OLD.name) UNION SELECT 'integrations', json_array(NEW.name);
END;
CREATE TRIGGER cloud_integrations_delete AFTER DELETE ON integrations
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken') AND OLD.name <> 'mail'
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'integrations' AND key IN (json_array(OLD.name));
    INSERT INTO cloud_outbox (kind, key) SELECT 'integrations', json_array(OLD.name);
END;
CREATE TRIGGER cloud_account_calendars_insert AFTER INSERT ON account_calendars
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'account_calendars' AND key IN (json_array(NEW.integration, NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'account_calendars', json_array(NEW.integration, NEW.id);
END;
CREATE TRIGGER cloud_account_calendars_update AFTER UPDATE ON account_calendars
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'account_calendars' AND key IN (json_array(OLD.integration, OLD.id), json_array(NEW.integration, NEW.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'account_calendars', json_array(OLD.integration, OLD.id) UNION SELECT 'account_calendars', json_array(NEW.integration, NEW.id);
END;
CREATE TRIGGER cloud_account_calendars_delete AFTER DELETE ON account_calendars
WHEN (SELECT state FROM cloud_copy) IN ('on', 'taken')
BEGIN
    DELETE FROM cloud_outbox WHERE kind = 'account_calendars' AND key IN (json_array(OLD.integration, OLD.id));
    INSERT INTO cloud_outbox (kind, key) SELECT 'account_calendars', json_array(OLD.integration, OLD.id);
END;
