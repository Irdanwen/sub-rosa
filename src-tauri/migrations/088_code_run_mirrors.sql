-- What the other devices of the account see of a code run (lot C6.1,
-- ADR-0130). One row per run, written by the device that runs it from its
-- code_runs and code_run_steps rows, and synchronised like every row in the
-- registry, sealed under the vault key. It never holds the folder's path
-- (project is the folder's last name only), a diff, a transcript or a file's
-- content. steps is the digest of the last twenty steps as a JSON array,
-- bounded to eight KiB. phase is working, waiting, idle or ended. id is the
-- run's UUID (the run id without its run_ prefix) because the service names
-- objects by UUID. device_id is the device that runs it, the only one that
-- writes the row. A received row is history and never resumes anything.
CREATE TABLE IF NOT EXISTS code_run_mirrors (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    device_id TEXT,
    title TEXT NOT NULL DEFAULT '',
    project TEXT NOT NULL DEFAULT '',
    engine TEXT NOT NULL,
    mode TEXT NOT NULL,
    model TEXT,
    budget_usd REAL,
    spent_usd REAL NOT NULL DEFAULT 0,
    status TEXT NOT NULL,
    phase TEXT NOT NULL,
    step_count INTEGER NOT NULL DEFAULT 0,
    steps TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    ended_at TEXT
);

CREATE INDEX IF NOT EXISTS code_run_mirrors_updated ON code_run_mirrors(updated_at);

-- A run of a temporary chat (ADR-0083) is marked on the run itself, at its
-- creation and whenever its chat is seen temporary, so it never gets a
-- mirror even after the chat is left and its row deleted.
ALTER TABLE code_runs ADD COLUMN temporary INTEGER NOT NULL DEFAULT 0;

-- Whether every app of the account reads run mirrors (the version gate of
-- ADR-0110 section 5). Until then no mirror leaves this device.
ALTER TABLE account_storage_state ADD COLUMN mirrors_ready INTEGER NOT NULL DEFAULT 0;

-- A run deleted on its device takes its mirror with it, and the mirror's
-- deletion leaves as a tombstone through the registry's own trigger.
CREATE TRIGGER IF NOT EXISTS code_run_mirrors_follow_runs AFTER DELETE ON code_runs
BEGIN
    DELETE FROM code_run_mirrors WHERE run_id = OLD.id;
END;
