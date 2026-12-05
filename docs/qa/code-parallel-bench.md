# Code: the bench of real parallelism (lot C7.7)

The plan asks for the real parallelism of a team's builders to be measured,
not promised. The bench has two parts: the free one, built and run here, and
the paid one, run at the gate of P7.

## The free bench (0 USD)

`src-tauri/src/code/team/parallel/bench.rs`, run with
`cargo test --features code-cli --lib -- code::team::parallel::bench --nocapture --test-threads=1`
(`C77_BENCH_OUT=<file>` writes the measures as JSON, `C77_TURN_MS=<ms>` sets
the time a fake model takes for a turn).

It goes through the product's own loop, executor, trees, watch, merges and
git; only the model is a script that sleeps. Three runs of the same loop:

1. six tasks (four with disjoint scopes, and a pair sharing `src/types.rs`),
   one builder at a time;
2. the same six, up to six builders at once;
3. two tasks whose declared scopes are disjoint and that both write the
   shared types file.

It counts the wall time, the turns, the most turns at once, the cards held
back by a scope that overlaps, the pauses, the conflicts and the merges.

Measured on the NUC (Debian 12, git 2.47, a slot of 7 cargo jobs), one run
each:

| Turn of the fake model | One at a time | Up to six at once | Most turns at once | Held back by the pair | Pauses |
|---|---|---|---|---|---|
| 0.5 s | 14.5 s | 15.5 s | 5 | 1 | 0 |
| 4 s | 56.2 s | 29.6 s | 5 | 1 | 0 |

The third run (the lie about the scope) ends with both tasks paused, none
merged and no conflict: the exit from the scope is seen before any merge
(4.0 s and 10.9 s).

What it says:

- the pair that shares a file is serialized, the four disjoint tasks and the
  pair's first card work together, and a merge never conflicts when the scopes
  are told true;
- the app's own work around each step (snapshots of the folder and of every
  tree before and after a turn, a worktree made, a merge) is about 0.7 s a
  step here and grows with the number of trees: with a model that takes half a
  second a turn it eats the gain, with one that takes four it leaves 1.9x
  (56 to 30 s). A real turn takes minutes, so the gain would be near the
  critical path (two tasks in a row for the pair), but that is the paid
  measure's to say, not this one's;
- it proves nothing about model quality, cost or what a real model does with
  a scope.

## The paid measure (devis, not run)

At the gate of P7, with real models, on the P0 bench's repository:

- the same three runs, each card with a budget of 1.00 USD (the loop never
  reserves past the sum of the cards' budgets, so that sum is the ceiling):
  6 + 6 + 2 cards = 14 USD at most;
- expected, from the plan's volume per card (600 000 input and 30 000 output
  tokens, split 10/75/5/3/7 % between roles): 40 to 60 % of the ceiling, so 6
  to 9 USD, which is about half of the gate's 15 to 20 USD;
- the number to read is the wall time of run 2 against run 1, with the spend
  of both within a few percent of each other (parallelism must not buy more
  work), the pauses and the conflicts;
- the quote of a team before its start (`code_team_loop_quote`) says the
  figure for the cards that are really made; nothing is spent until a person
  confirms it.

## The bench of cuts of the trees (pass 2, part of the gate of P7)

Free (0 USD), run on a machine of its own after `cargo test --features code-cli --lib --no-run`:

`python3 -I scripts/code-team-cuts.py <test binary> trees:2`

A real worker (`parallel/cuts.rs`, `cuts_worker`) makes trees, merges them or
clears one, and is killed with SIGKILL (exact pid) at each of seven points
(a tree's row, its worktree, a merge's three points, a cleanup's two) and at
random instants. The launch's own restart then runs and the invariants of
ADR-0018 for trees are read: no tree made twice or lost, one merge a card and
none half written, nothing cleared outside the cleared folder. A worker that
was not killed is a failure, so every planned death happens. In the ordinary
gate, `every_point_is_cut_and_the_restart_settles` cuts the same seven points
in memory.
