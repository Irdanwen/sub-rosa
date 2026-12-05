-- The team's queue on a run mirror (lot C7.6, ADR-0132 addendum of
-- 2026-11-30). A run that a team works carries a bounded digest of its
-- queue: its status, what it waits for, what it spent, its tasks and the
-- pilot's open question. NULL for every other run, and for a row older than
-- this file. The phone reads it and answers nothing from it.
ALTER TABLE code_run_mirrors ADD COLUMN team TEXT;
