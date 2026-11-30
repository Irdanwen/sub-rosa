-- How many questions a code run has put to the oracle (lot C8.6, second
-- pass, ADR-0149 addendum). The count lives in the run's own row and not in
-- the memory of the process, so a restart of the app never gives a run its
-- twelve questions back. The limit is the router rules' max_calls_per_run.
ALTER TABLE code_runs ADD COLUMN oracle_questions INTEGER NOT NULL DEFAULT 0;
