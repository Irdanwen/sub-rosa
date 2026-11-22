-- The provenance journal of a code run (lot C8.2, ADR-0131). Comments here
-- carry no semicolon, the runner splits on them.
--
-- One row per event, appended to only, chained by hash. seq counts from 1
-- per run. type is the event's type (run.started, tool.call, write,
-- approval, model.usage, condensation, checkpoint and the others ADR-0131
-- lists). at is when the app recorded it (RFC 3339, UTC, milliseconds).
-- body is the event's canonical JSON, exactly the bytes ADR-0131 names.
-- prev_hash is the hash of the run's row before it (64 zeros for the
-- first), hash the SHA-256 (hex) of the row's canonical line, which the app
-- computes and a verifier recomputes: SQLite has no SHA-256 to check it
-- here, so this file only keeps the order and the links honest.
--
-- The table stays on this device. It is not synchronised: the mirror
-- (088) remains the phone's only view of a run, and the journal leaves the
-- device only as a git note the person pushes.
CREATE TABLE IF NOT EXISTS code_run_events (
    run_id TEXT NOT NULL REFERENCES code_runs(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL CHECK (seq >= 1),
    type TEXT NOT NULL CHECK (length(type) BETWEEN 1 AND 64),
    at TEXT NOT NULL,
    body TEXT NOT NULL,
    prev_hash TEXT NOT NULL CHECK (length(prev_hash) = 64),
    hash TEXT NOT NULL CHECK (length(hash) = 64),
    PRIMARY KEY (run_id, seq)
);

-- A row comes at the next number of its run only, linked to the row before
-- it. This also refuses an INSERT OR REPLACE, whose conflict would remove a
-- row without the delete trigger below.
CREATE TRIGGER IF NOT EXISTS code_run_events_next_only
BEFORE INSERT ON code_run_events
WHEN NEW.seq IS NOT (SELECT COALESCE(MAX(seq), 0) + 1 FROM code_run_events WHERE run_id = NEW.run_id)
    OR NEW.prev_hash IS NOT COALESCE(
        (SELECT hash FROM code_run_events WHERE run_id = NEW.run_id ORDER BY seq DESC LIMIT 1),
        '0000000000000000000000000000000000000000000000000000000000000000')
BEGIN
    SELECT RAISE(ABORT, 'the provenance journal is appended to only');
END;

CREATE TRIGGER IF NOT EXISTS code_run_events_never_rewritten
BEFORE UPDATE ON code_run_events
BEGIN
    SELECT RAISE(ABORT, 'the provenance journal is appended to only');
END;

-- A row goes only with its run (the cascade of a run removed): never alone.
CREATE TRIGGER IF NOT EXISTS code_run_events_kept
BEFORE DELETE ON code_run_events
WHEN EXISTS (SELECT 1 FROM code_runs WHERE id = OLD.run_id)
BEGIN
    SELECT RAISE(ABORT, 'the provenance journal is appended to only');
END;

-- A run with a journal is never replaced: an INSERT OR REPLACE of its id
-- would remove it, and its journal with it, without any delete trigger.
CREATE TRIGGER IF NOT EXISTS code_run_events_run_never_replaced
BEFORE INSERT ON code_runs
WHEN EXISTS (SELECT 1 FROM code_run_events WHERE run_id = NEW.id)
BEGIN
    SELECT RAISE(ABORT, 'a run with a provenance journal is never replaced');
END;

-- The run's print key: 32 random bytes the journal keys its prints with
-- (HMAC-SHA256 of a command, a message, a rule, a name it does not show).
-- It stays on this device, in no line and no note, and goes with its run.
-- A verifier never needs it, the chain covers each line as written.
CREATE TABLE IF NOT EXISTS code_run_event_keys (
    run_id TEXT PRIMARY KEY NOT NULL REFERENCES code_runs(id) ON DELETE CASCADE,
    secret BLOB NOT NULL CHECK (length(secret) = 32)
);

-- What a run's journal lost, kept where every process reads it (lot C8.2,
-- second pass, M3). `lost` counts the lines a process could not write. A
-- row of `code_run_event_follows` is a process that follows the run's
-- journal now, written when it starts following and removed when it
-- settles (its losses added to `lost` first). A checkpoint sealed while
-- another process's row stands (that process died before it settled, or
-- writes still) counts it as a loss: a journal is never sealed complete
-- over lines no one can account for.
CREATE TABLE IF NOT EXISTS code_run_event_losses (
    run_id TEXT PRIMARY KEY NOT NULL REFERENCES code_runs(id) ON DELETE CASCADE,
    lost INTEGER NOT NULL DEFAULT 0 CHECK (lost >= 0) CHECK (typeof(lost) = 'integer')
);

CREATE TABLE IF NOT EXISTS code_run_event_follows (
    run_id TEXT NOT NULL REFERENCES code_runs(id) ON DELETE CASCADE,
    follower TEXT NOT NULL,
    since TEXT NOT NULL,
    PRIMARY KEY (run_id, follower)
);

-- A run's losses only grow, and go only with their run (lot C8.2, third
-- pass, N6). An update that lowers them or moves them to another run, a
-- delete while the run stands, and an insert over a row (an upsert, an
-- INSERT OR REPLACE, whose conflict would remove the row without the
-- delete trigger) are refused: the app adds to a row by an update, and
-- inserts only the first. Against the app's own bugs, not against a
-- connection that writes the database (ADR-0131, the threat model).
CREATE TRIGGER IF NOT EXISTS code_run_event_losses_only_grow
BEFORE UPDATE ON code_run_event_losses
WHEN NEW.lost < OLD.lost OR NEW.run_id IS NOT OLD.run_id
BEGIN
    SELECT RAISE(ABORT, 'the losses of a provenance journal never decrease');
END;

CREATE TRIGGER IF NOT EXISTS code_run_event_losses_kept
BEFORE DELETE ON code_run_event_losses
WHEN EXISTS (SELECT 1 FROM code_runs WHERE id = OLD.run_id)
BEGIN
    SELECT RAISE(ABORT, 'the losses of a provenance journal never decrease');
END;

CREATE TRIGGER IF NOT EXISTS code_run_event_losses_never_replaced
BEFORE INSERT ON code_run_event_losses
WHEN EXISTS (SELECT 1 FROM code_run_event_losses WHERE run_id = NEW.run_id)
BEGIN
    SELECT RAISE(ABORT, 'the losses of a provenance journal never decrease');
END;

-- A follow mark is written and removed, never rewritten. Its removal is
-- what a follower that settled does, so no trigger can tell it from a
-- connection that removes it: that is in the threat model, not here.
CREATE TRIGGER IF NOT EXISTS code_run_event_follows_never_rewritten
BEFORE UPDATE ON code_run_event_follows
BEGIN
    SELECT RAISE(ABORT, 'a provenance follow mark is never rewritten');
END;

-- A count of losses is a whole number (lot C8.2, finishing, D5): SQLite
-- orders a TEXT above every INTEGER, so a text written there would pass
-- the checks above and read as a number no one wrote. The CHECK on the
-- column says it for a table made by this form. These two triggers say it
-- for a table an earlier form of 086 made, which a CHECK cannot be added
-- to (086 never shipped, but a library replays its earlier forms).
CREATE TRIGGER IF NOT EXISTS code_run_event_losses_inserted_whole
BEFORE INSERT ON code_run_event_losses
WHEN typeof(NEW.lost) IS NOT 'integer' OR NEW.lost < 0
BEGIN
    SELECT RAISE(ABORT, 'the losses of a provenance journal are a whole number');
END;

CREATE TRIGGER IF NOT EXISTS code_run_event_losses_updated_whole
BEFORE UPDATE ON code_run_event_losses
WHEN typeof(NEW.lost) IS NOT 'integer'
BEGIN
    SELECT RAISE(ABORT, 'the losses of a provenance journal are a whole number');
END;

-- A follow mark is never written over either (finishing, D5): an INSERT
-- OR REPLACE of a mark that stands would rewrite its since, its conflict
-- removing the row without any trigger. The app inserts a mark once, when
-- it starts following, and a mark that stands is a loss of its own.
CREATE TRIGGER IF NOT EXISTS code_run_event_follows_never_replaced
BEFORE INSERT ON code_run_event_follows
WHEN EXISTS (
    SELECT 1 FROM code_run_event_follows
    WHERE run_id = NEW.run_id AND follower = NEW.follower
)
BEGIN
    SELECT RAISE(ABORT, 'a provenance follow mark is never rewritten');
END;
