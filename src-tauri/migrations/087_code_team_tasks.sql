-- A team's task cards (lot C7.2, plan section 8). Comments here carry no
-- semicolon, the runner splits on them.
--
-- code_team_tasks is a child of council_mandates: a team's work comes out of
-- a council sitting (or at least its objection seat), and the lead splits
-- that mandate into cards. Deleting the mandate is the cancel, and its cards
-- and their logs go with it.
--
-- request is the person's request word for word, copied by the app from
-- council_mandates.request when the card is made, never from what a model
-- wrote. request_sha256 is its print. Neither changes afterwards, nor the
-- mandate a card belongs to, and a card is not deleted alone.
--
-- interface is what the task must expose (signatures, a command, a route),
-- named so the check author does not draw the API. check_kind is
-- red_green, green_green, proof or none. scope_json is the principal scope
-- (the files the task mainly touches, not exclusive). budget_usd is the
-- card's budget, spent_usd what it cost so far. status is one of a closed
-- list, pending until the loop of lot C7.5 drives it.
CREATE TABLE IF NOT EXISTS code_team_tasks (
    id TEXT PRIMARY KEY NOT NULL,
    mandate_id TEXT NOT NULL REFERENCES council_mandates(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    request TEXT NOT NULL,
    request_sha256 TEXT NOT NULL,
    title TEXT NOT NULL,
    objective TEXT NOT NULL,
    interface TEXT NOT NULL DEFAULT '',
    check_kind TEXT NOT NULL CHECK (check_kind IN ('red_green', 'green_green', 'proof', 'none')),
    scope_json TEXT NOT NULL DEFAULT '[]',
    budget_usd REAL NOT NULL CHECK (budget_usd > 0),
    spent_usd REAL NOT NULL DEFAULT 0 CHECK (spent_usd >= 0),
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'checks', 'building', 'checking', 'done', 'failed', 'paused')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (mandate_id, position)
);

CREATE INDEX IF NOT EXISTS code_team_tasks_mandate ON code_team_tasks(mandate_id, position);

-- The log of a card's questions and answers, appended to only. seq counts
-- from 1 per card. author is person, lead, builder, check_author, council or
-- app. answers is the seq of the question an answer answers. A row is never
-- rewritten, and never removed while its card stands.
CREATE TABLE IF NOT EXISTS code_team_task_log (
    task_id TEXT NOT NULL REFERENCES code_team_tasks(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL CHECK (seq >= 1),
    kind TEXT NOT NULL CHECK (kind IN ('question', 'answer')),
    author TEXT NOT NULL CHECK (author IN ('person', 'lead', 'builder', 'check_author', 'council', 'app')),
    text TEXT NOT NULL,
    answers INTEGER,
    created_at TEXT NOT NULL,
    PRIMARY KEY (task_id, seq)
);

-- A row comes at the next number of its card only. This also refuses an
-- INSERT OR REPLACE, whose conflict would remove a row without the delete
-- trigger below.
CREATE TRIGGER IF NOT EXISTS code_team_task_log_next_only
BEFORE INSERT ON code_team_task_log
WHEN NEW.seq IS NOT (SELECT COALESCE(MAX(seq), 0) + 1 FROM code_team_task_log WHERE task_id = NEW.task_id)
BEGIN
    SELECT RAISE(ABORT, 'the task log is appended to only');
END;

CREATE TRIGGER IF NOT EXISTS code_team_tasks_never_replaced
BEFORE INSERT ON code_team_tasks
WHEN EXISTS (SELECT 1 FROM code_team_tasks WHERE id = NEW.id OR (mandate_id = NEW.mandate_id AND position = NEW.position))
BEGIN
    SELECT RAISE(ABORT, 'a card keeps the request word for word');
END;

CREATE TRIGGER IF NOT EXISTS code_team_task_log_never_rewritten
BEFORE UPDATE ON code_team_task_log
BEGIN
    SELECT RAISE(ABORT, 'the task log is appended to only');
END;

CREATE TRIGGER IF NOT EXISTS code_team_task_log_kept
BEFORE DELETE ON code_team_task_log
WHEN EXISTS (SELECT 1 FROM code_team_tasks WHERE id = OLD.task_id)
BEGIN
    SELECT RAISE(ABORT, 'the task log is appended to only');
END;

CREATE TRIGGER IF NOT EXISTS code_team_tasks_request_fixed
BEFORE UPDATE OF request, request_sha256, mandate_id, position ON code_team_tasks
BEGIN
    SELECT RAISE(ABORT, 'a card keeps the request word for word');
END;

CREATE TRIGGER IF NOT EXISTS code_team_tasks_kept
BEFORE DELETE ON code_team_tasks
WHEN EXISTS (SELECT 1 FROM council_mandates WHERE id = OLD.mandate_id)
BEGIN
    SELECT RAISE(ABORT, 'a card goes with its mandate only');
END;

-- A mandate that has cards is never replaced: an INSERT OR REPLACE of its id
-- would remove it, and its cards and their log with it, without any delete
-- trigger. Deleting it stays the cancel.
CREATE TRIGGER IF NOT EXISTS code_team_mandate_never_replaced
BEFORE INSERT ON council_mandates
WHEN EXISTS (SELECT 1 FROM code_team_tasks WHERE mandate_id = NEW.id)
BEGIN
    SELECT RAISE(ABORT, 'a mandate with task cards is never replaced');
END;
