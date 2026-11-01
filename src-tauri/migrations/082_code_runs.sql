-- Code runs (ADR-0124). One row per run of Code mode in a chat or of the
-- headless code command line, written before the run's first step and kept
-- after it ends, so the timeline outlives the process that recorded it.
-- source is app or cli. engine is hermes for now (claude_code and opencode
-- arrive with their adapters). mode is build or plan. status is running,
-- completed, failed, budget_exceeded, interrupted or stopped.
CREATE TABLE IF NOT EXISTS code_runs (
    id TEXT PRIMARY KEY,
    folder TEXT NOT NULL,
    session_id TEXT,
    engine TEXT NOT NULL,
    mode TEXT NOT NULL,
    model TEXT,
    budget_usd REAL,
    spent_usd REAL NOT NULL DEFAULT 0,
    status TEXT NOT NULL,
    source TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS code_runs_session ON code_runs(session_id, created_at);
