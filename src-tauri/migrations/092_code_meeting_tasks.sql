-- A code task born of a meeting note (lot C8.4, ADR-0146 and its addendum of
-- the second pass). The row keeps no sentence of the meeting: no spec, no
-- line set aside, no title. It keeps the note it came from, the folder the
-- person chose, the print of the spec they accepted, the passage's place
-- (turn indexes and times the app resolved itself), the random reference a
-- pull request cites (never the note's id, which is also its object id on
-- the account service), the run it started, and the spec's prints (third
-- pass, M-a: every run of three words and every line of the run's first
-- message, folded, hashed with a salt of the task's own and cut to 32 bits,
-- so the app recognises the spec in what the person sends without keeping
-- a sentence of it). A branch of a meeting's chat gets a launched row of its
-- own, the same task's copy, so it inherits the origin (third pass, b2). The spec itself lives in
-- the app's memory while the person reads it, never on disk.
-- Local only: no synchronised class reads this table.
-- A row goes with its note: the trigger below removes it on every path that
-- deletes a note, the app's own delete and a deletion another device sent.
-- status: proposed (a model wrote it, nothing can start from it), accepted
-- (the person's gesture in the window, with the print they read), launched
-- (bound once to the run of the chat that started in Plan mode).
-- An earlier draft of this file kept the spec and the lines set aside, a key
-- said aloud among them. It never shipped. The table is dropped first, so a
-- database that ran that draft keeps none of it: the runner replays a file
-- whose text changed. Once shipped, this file is never edited again, since
-- an edit would replay the drop with it.
DROP TABLE IF EXISTS code_meeting_tasks;

CREATE TABLE code_meeting_tasks (
    id TEXT PRIMARY KEY,
    note_id TEXT NOT NULL,
    folder TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('proposed', 'accepted', 'launched')),
    reference TEXT NOT NULL,
    print TEXT,
    spec_prints TEXT,
    from_turn INTEGER,
    to_turn INTEGER,
    from_ms INTEGER,
    to_ms INTEGER,
    model TEXT NOT NULL,
    prompt_version TEXT NOT NULL,
    cost_usd REAL,
    run_id TEXT,
    session_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS code_meeting_tasks_note
    ON code_meeting_tasks (note_id, created_at);

CREATE INDEX IF NOT EXISTS code_meeting_tasks_session
    ON code_meeting_tasks (session_id);

CREATE INDEX IF NOT EXISTS code_meeting_tasks_reference
    ON code_meeting_tasks (reference);

CREATE TRIGGER IF NOT EXISTS code_meeting_tasks_go_with_their_note
AFTER DELETE ON notes
BEGIN
    DELETE FROM code_meeting_tasks WHERE note_id = old.id;
END;
