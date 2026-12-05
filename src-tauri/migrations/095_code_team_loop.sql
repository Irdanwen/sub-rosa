-- The loop of a team (lot C7.5, plan section 8): the seven phases as rows.
-- Comments here carry no semicolon, the runner splits on them.
--
-- code_team_loops is one row per mandate whose cards are being driven. It
-- freezes what the loop runs on: the roster (the models of the seats), the
-- folder (the tree, one writer each), the cap of each role in dollars, and
-- the repository brief every prompt starts with, and its print. format is the
-- version of the rows the loop wrote, a row of a later version is never
-- read by this one. builder_session is the builder's session kept from one
-- task to the next (empty after a failed reprise).
--
-- code_team_lines is the loop's ledger, one row per turn or app step of a
-- phase, appended and settled but never rewritten. A paid call writes its
-- line BEFORE it is made (state intended, reserved_usd held against the
-- role and the card) and settles it after (state answered once its reply is
-- kept, settled once the app took what it needed from it). A line still
-- intended in a process that did not make the call is lost: it may have
-- been billed, its reservation is counted as spent, and it is never made
-- again but by a reprise, counted. attempt is the number of reprises the
-- task has used, never more than two.
CREATE TABLE IF NOT EXISTS code_team_loops (
    mandate_id TEXT PRIMARY KEY NOT NULL REFERENCES council_mandates(id) ON DELETE CASCADE,
    format INTEGER NOT NULL CHECK (format >= 1),
    composition TEXT NOT NULL,
    roster_json TEXT NOT NULL,
    tree TEXT NOT NULL CHECK (length(tree) > 0),
    caps_json TEXT NOT NULL,
    brief TEXT NOT NULL DEFAULT '',
    brief_sha256 TEXT NOT NULL DEFAULT '',
    builder_session TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL CHECK (status IN ('running', 'waiting', 'stopped', 'finished', 'failed')),
    waiting TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- One loop at a time writes in a tree: a running or waiting loop owns its folder.
CREATE UNIQUE INDEX IF NOT EXISTS code_team_loops_one_per_tree
ON code_team_loops(tree) WHERE status IN ('running', 'waiting');

CREATE TABLE IF NOT EXISTS code_team_lines (
    id TEXT PRIMARY KEY NOT NULL,
    mandate_id TEXT NOT NULL REFERENCES council_mandates(id) ON DELETE CASCADE,
    n INTEGER NOT NULL CHECK (n >= 1),
    task_id TEXT NOT NULL,
    phase TEXT NOT NULL CHECK (phase IN ('interview', 'mandate', 'checks', 'code', 'control', 'decision', 'finish')),
    attempt INTEGER NOT NULL CHECK (attempt >= 0 AND attempt <= 2),
    turn INTEGER NOT NULL CHECK (turn >= 0),
    role TEXT NOT NULL CHECK (role IN ('app', 'lead', 'builder', 'check_author', 'objection', 'verdict')),
    tree TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('intended', 'answered', 'settled', 'lost')),
    outcome TEXT NOT NULL DEFAULT '',
    paid INTEGER NOT NULL CHECK (paid IN (0, 1)),
    reserved_usd REAL NOT NULL DEFAULT 0 CHECK (reserved_usd >= 0),
    cost_usd REAL NOT NULL DEFAULT 0 CHECK (cost_usd >= 0),
    reply TEXT NOT NULL DEFAULT '',
    detail_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (mandate_id, n),
    UNIQUE (mandate_id, task_id, phase, attempt, turn, role)
);

CREATE INDEX IF NOT EXISTS code_team_lines_mandate ON code_team_lines(mandate_id, n);

-- One turn at a time for a card: a second line cannot be open beside one.
CREATE UNIQUE INDEX IF NOT EXISTS code_team_lines_one_turn_per_card
ON code_team_lines(task_id) WHERE task_id <> '' AND state IN ('intended', 'answered');

-- One builder at a time writes in a tree, whatever the mandate.
CREATE UNIQUE INDEX IF NOT EXISTS code_team_lines_one_writer_per_tree
ON code_team_lines(tree) WHERE role = 'builder' AND state IN ('intended', 'answered');

-- A line that is settled or lost stays so, and nothing removes a line while
-- its mandate stands.
CREATE TRIGGER IF NOT EXISTS code_team_lines_final
BEFORE UPDATE ON code_team_lines
WHEN OLD.state IN ('settled', 'lost') OR (OLD.state = 'answered' AND NEW.state = 'intended')
BEGIN
    SELECT RAISE(ABORT, 'a settled line of the loop stays as it was');
END;

CREATE TRIGGER IF NOT EXISTS code_team_lines_identity_fixed
BEFORE UPDATE OF id, mandate_id, n, task_id, phase, attempt, turn, role, tree, paid, reserved_usd, created_at ON code_team_lines
BEGIN
    SELECT RAISE(ABORT, 'a line of the loop keeps what it intended');
END;

CREATE TRIGGER IF NOT EXISTS code_team_lines_kept
BEFORE DELETE ON code_team_lines
WHEN EXISTS (SELECT 1 FROM council_mandates WHERE id = OLD.mandate_id)
BEGIN
    SELECT RAISE(ABORT, 'a line of the loop goes with its mandate only');
END;

CREATE TRIGGER IF NOT EXISTS code_team_lines_never_replaced
BEFORE INSERT ON code_team_lines
WHEN EXISTS (SELECT 1 FROM code_team_lines WHERE id = NEW.id)
BEGIN
    SELECT RAISE(ABORT, 'a line of the loop is never replaced');
END;
