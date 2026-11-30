-- Parallel builders of a team (lot C7.7, plan section 8, ADR-0132 and
-- ADR-0014 addenda). Comments here carry no semicolon, the runner splits on
-- them.
--
-- A loop that works in parallel gives each card a git worktree of its own
-- under the granted folder, <folder>/.subrosa/worktrees/<card>. parallel is
-- the number of builders at most at once (0 is the sequential loop of lot
-- C7.5, one tree, unchanged). main_ref is the branch the folder had checked
-- out when the first tree was made, expected_head the commit the loop left
-- it on: a merge goes on only while the branch is still there, and a branch
-- the person moved is a base that moved, which goes back to the pilot.
ALTER TABLE code_team_loops ADD COLUMN parallel INTEGER NOT NULL DEFAULT 0 CHECK (parallel >= 0 AND parallel <= 8);
ALTER TABLE code_team_loops ADD COLUMN main_ref TEXT NOT NULL DEFAULT '';
ALTER TABLE code_team_loops ADD COLUMN expected_head TEXT NOT NULL DEFAULT '';

-- One tree per card, a durable state (ADR-0018): the row is written BEFORE
-- git touches the disk (creating), so a restart reads it, adopts the tree it
-- finds and never makes one again nor loses one in progress.
--
-- rel is the tree's place under root, never anything else than
-- .subrosa/worktrees/<card>. dev and ino are the identity of the folder
-- (a cleanup removes a folder only while it still IS that one). base_commit
-- is the branch's commit when the tree was made.
--
-- phase is creating, ready, paused (the pilot decides), merging (one at a
-- time per folder, merge_from the branch's commit, merge_tree the tree that
-- merge makes and merge_commit the commit that holds it, all written before
-- anything of the person's folder is), merged, discarded (never merged) and
-- cleaned (the folder is gone). It only goes forward.
CREATE TABLE IF NOT EXISTS code_team_trees (
    id TEXT PRIMARY KEY NOT NULL,
    mandate_id TEXT NOT NULL REFERENCES council_mandates(id) ON DELETE CASCADE,
    task_id TEXT NOT NULL UNIQUE REFERENCES code_team_tasks(id) ON DELETE CASCADE,
    root TEXT NOT NULL CHECK (length(root) > 0),
    rel TEXT NOT NULL CHECK (length(rel) > 0),
    branch TEXT NOT NULL CHECK (length(branch) > 0),
    base_commit TEXT NOT NULL,
    main_ref TEXT NOT NULL,
    dev TEXT NOT NULL DEFAULT '',
    ino TEXT NOT NULL DEFAULT '',
    phase TEXT NOT NULL CHECK (phase IN ('creating', 'ready', 'paused', 'merging', 'merged', 'discarded', 'cleaned')),
    reason TEXT NOT NULL DEFAULT '',
    branch_tip TEXT NOT NULL DEFAULT '',
    merge_from TEXT NOT NULL DEFAULT '',
    merge_tree TEXT NOT NULL DEFAULT '',
    merge_commit TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (root, rel),
    UNIQUE (root, branch)
);

CREATE INDEX IF NOT EXISTS code_team_trees_mandate ON code_team_trees(mandate_id);

-- Two merges never run together in a folder: a second one finds the first
-- one's row and is refused by the write itself.
CREATE UNIQUE INDEX IF NOT EXISTS code_team_trees_one_merge_per_root
ON code_team_trees(root) WHERE phase = 'merging';

CREATE TRIGGER IF NOT EXISTS code_team_trees_identity_fixed
BEFORE UPDATE OF id, mandate_id, task_id, root, rel, branch, base_commit, main_ref, created_at ON code_team_trees
BEGIN
    SELECT RAISE(ABORT, 'a tree keeps what it was made with');
END;

CREATE TRIGGER IF NOT EXISTS code_team_trees_phase_forward
BEFORE UPDATE OF phase ON code_team_trees
WHEN OLD.phase <> NEW.phase AND NOT (
    (OLD.phase = 'creating' AND NEW.phase IN ('ready', 'discarded'))
    OR (OLD.phase = 'ready' AND NEW.phase IN ('paused', 'merging', 'discarded'))
    OR (OLD.phase = 'paused' AND NEW.phase IN ('ready', 'discarded'))
    OR (OLD.phase = 'merging' AND NEW.phase IN ('merged', 'paused', 'ready'))
    OR (OLD.phase IN ('merged', 'discarded') AND NEW.phase = 'cleaned')
)
BEGIN
    SELECT RAISE(ABORT, 'a tree only goes forward');
END;

CREATE TRIGGER IF NOT EXISTS code_team_trees_kept
BEFORE DELETE ON code_team_trees
WHEN EXISTS (SELECT 1 FROM council_mandates WHERE id = OLD.mandate_id)
BEGIN
    SELECT RAISE(ABORT, 'a tree goes with its mandate only');
END;

CREATE TRIGGER IF NOT EXISTS code_team_trees_never_replaced
BEFORE INSERT ON code_team_trees
WHEN EXISTS (SELECT 1 FROM code_team_trees WHERE id = NEW.id OR task_id = NEW.task_id)
BEGIN
    SELECT RAISE(ABORT, 'a tree is never replaced');
END;

-- A card that waits for another: the pilot serialized the two, because they
-- both needed what only one may change. The card starts when the other one
-- is done and merged, never before.
CREATE TABLE IF NOT EXISTS code_team_serial (
    task_id TEXT PRIMARY KEY NOT NULL REFERENCES code_team_tasks(id) ON DELETE CASCADE,
    after_task_id TEXT NOT NULL REFERENCES code_team_tasks(id) ON DELETE CASCADE,
    CHECK (task_id <> after_task_id)
);

CREATE TRIGGER IF NOT EXISTS code_team_serial_same_mandate
BEFORE INSERT ON code_team_serial
WHEN (SELECT mandate_id FROM code_team_tasks WHERE id = NEW.task_id) IS NOT (SELECT mandate_id FROM code_team_tasks WHERE id = NEW.after_task_id)
BEGIN
    SELECT RAISE(ABORT, 'two cards are serialized within one mandate');
END;
