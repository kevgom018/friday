-- Schema version 3. The integrations the user has connected. How to start each one is in
-- friday.toml, and what a service needs to let Friday in is in the OS keychain, never here.
CREATE TABLE integrations (
    name         TEXT PRIMARY KEY,
    connected    INTEGER NOT NULL,
    last_refresh TEXT,                  -- the last time it answered
    problem      TEXT                   -- what went wrong the last time, for the user
);
