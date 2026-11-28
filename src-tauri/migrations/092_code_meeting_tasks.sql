-- A code task born of a meeting note (lot C8.4, ADR-0146). The spec a model
-- proposed from the note's transcript, the spec the person accepted after
-- reading and editing it, the folder they chose, and the run it started.
-- Local only: no synchronised class reads this table, and it never holds a
-- turn of the transcript, only the spec and the passage's place (turn
-- indexes and times the app resolved itself).
-- status: proposed (a model wrote it, nothing can start from it), accepted
-- (the person's gesture in the window, with the print they read), launched
-- (bound once to the run of the chat that started in Plan mode).
CREATE TABLE IF NOT EXISTS code_meeting_tasks (
    id TEXT PRIMARY KEY,
    note_id TEXT NOT NULL,
    folder TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('proposed', 'accepted', 'launched')),
    proposed TEXT NOT NULL,
    accepted TEXT,
    print TEXT,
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
