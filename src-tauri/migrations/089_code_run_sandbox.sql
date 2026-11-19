-- Whether a code run's agent ran under an OS sandbox (lot C6.4, ADR-0130
-- addendum of 2026-11-18). A run of the code service on Linux, or on any
-- machine without one, runs without it, and the phone that follows or
-- answers that run says so. 1 under the sandbox, 0 without, NULL when the
-- run's device did not say (a run of the app, whose Code mode runs only
-- under the macOS jail, or a row older than this file). The mirror carries
-- it as it is, never more.
ALTER TABLE code_runs ADD COLUMN sandboxed INTEGER;
ALTER TABLE code_run_mirrors ADD COLUMN sandboxed INTEGER;
