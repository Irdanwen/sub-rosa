-- The steps of a code run (ADR-0124). Step 0 is the folder when the run
-- started. Each later step is what one tool call changed (attribution tool),
-- what a background process it started wrote after it returned
-- (background, kept by a rewind unless asked), what the person changed
-- outside every call (hand, never undone by a rewind) or a return to an earlier step (rewind, with
-- rewound_to). tree and before_tree name trees in the run's shadow store
-- under the app's data folder, files is a JSON array of the paths the step
-- changed relative to the folder, uncertain is a JSON array of those whose
-- change the call may not have made (kept by a rewind unless asked), and
-- cost_usd is what the run spent since the previous step when it is known.
CREATE TABLE IF NOT EXISTS code_run_steps (
    run_id TEXT NOT NULL REFERENCES code_runs(id) ON DELETE CASCADE,
    n INTEGER NOT NULL,
    attribution TEXT NOT NULL,
    tool_call_id TEXT,
    tool_name TEXT,
    args_digest TEXT,
    strategy TEXT,
    tree TEXT NOT NULL,
    before_tree TEXT,
    files TEXT NOT NULL,
    uncertain TEXT,
    rewound_to INTEGER,
    cost_usd REAL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (run_id, n)
);
