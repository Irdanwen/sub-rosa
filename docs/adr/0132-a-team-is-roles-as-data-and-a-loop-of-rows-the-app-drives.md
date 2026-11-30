---
status: accepted
date: 2026-11-30
---

# ADR-0132: A team is roles as data and a loop of rows the app drives

Lots C7.1 to C7.5 of the Code plan (palier P7, plan section 8). Builds on
[ADR-0034](0034-the-council-issues-a-verifiable-mandate.md) (plural
deliberation, single execution, a verdict on other weights than the
author's), [ADR-0018](0018-ios-background-work-is-durable-rows.md) (work is
a row, liveness a question of the process), [ADR-0126](0126-code-rules-judge-each-command-and-ask-what-they-cannot-read.md)
(the code rules) and [ADR-0140](0140-the-jail-writes-nothing-read-outside-it.md)
(the jail). Migrations 087 (the cards) and 095 (the loop).

## Context

A team (a lead, a builder, a check author, an objection seat and verdict
seats) takes a long task that a single agent drops. Three ways it fails
without a decision: models choose who speaks next and the bill has no end;
a model says "it is green" and nobody ran anything; a restart loses the
team, or, worse, repeats a call that was paid for.

## Decision

1. **Roles are data**, read whole from `code/team/roles.json` and applied by
   the code service at every `pre_tool_call`, on the session id the app
   bound at `session.create`. A role only removes tools; what it allows is
   then judged by Plan or Build and the code rules as before. Not
   `subrosa_guard.py` (it reads a ledger file and has no loopback) and not
   the runtime's environment (one per process) or its toolsets (global to
   the process in 0.19). Family constraints (verdict and check author never
   on the builder's weights, the objection seat never on the author's) are
   refused when saved, with no last-resort fallback onto the avoided family.
2. **Cards are rows** (087): a child of `council_mandates`, the person's
   request copied by SQL, a log appended to only, bounds refused and never
   cut.
3. **Checks are adopted, never written into the product** (C7.3, C7.4): a
   store outside the jail with prints, run by the app with its own command
   line; the exit code decides; any diff touching a check or the harness
   fails the task. The builder reads the checks (as text in its prompt) and
   owns none.
4. **The loop is the app's, over rows** (C7.5, 095, `code::team::orchestrator`):
   - the seven phases are lines (`interview`, `mandate`, `checks`, `code`,
     `control`, `decision`, `finish`); what comes next is a pure function of
     the rows (`plan::next`), never a model's choice;
   - a **paid call writes its line before it is made**, and that one write is
     the intent, the reservation (against the role's cap and the card's
     budget, in one transaction) and the "maybe billed" a restart reads;
   - a line is `intended`, then `answered` (the reply is kept, the cost
     counted, the app's free step on it still to make), then `settled`; a
     line left `intended` by a process that did not make the call is `lost`:
     possibly billed, its reservation counted as spent, final;
   - a **restart never repeats a settled paid call**: it makes the free step
     of an `answered` line again, and asks again for a `lost` one only as a
     **counted reprise**; a card has two reprises in all (a red control, a
     refused batch, a silent turn, a lost call each use one), then the pilot
     decides (replan or split into new cards, ask the person, stop), and no
     reprise is ever given back;
   - **one turn at a time for a card and one writer a tree**, by two partial
     unique indexes and one on live loops per folder, not by a check that
     could be forgotten;
   - **fail closed**: a row of a later version, a word this build does not
     know, an outcome that does not belong to its phase, a role without a
     model the operator serves or without a price, a store whose print
     changed: the loop stops and says why; no phase is skipped;
   - **whether a line is live is the process's** (`drive::live`, memory), as
     the verdict's `SittingClaim`: after a restart nothing is live, which is
     how the dead lines are known.
5. **The window makes the turns of the sessions** (`june://code-team` event,
   `code_team_loop_report` command): the loop writes the line, emits, and
   returns; no promise or bare task waits for a model. The app makes the
   adoption, the control and the seats' judgement itself.
6. **The budget is by role, quoted before the start**: caps are the cards'
   budgets split by the plan's shares (10 % lead, 75 % builder, 15 % checks
   and control); a quote priced with the operator's table ("to measure")
   refuses the start past the cards' budgets unless the person confirms; a
   role without a cap, or a seat without a price, spends nothing. An
   incomplete usage counts at least its prudent estimate, a call that never
   answered its whole reservation.
7. **A repository brief heads every prompt**, byte for byte, and the builder's
   session is kept from one task to the next, made new after a reprise that
   failed.

## Alternatives rejected

- Models deciding who speaks (free discussion): ADR-0034 refused it.
- Awaiting a model's turn in a task: lost at a restart, contrary to ADR-0018.
- A row's state as liveness: a warm resume would run a turn twice.
- Counting a lost call as free and replaying it: pays twice.
- Per-role budgets enforced after the call: a role would pass its cap once
  per call.

## Consequences

- The surface (C7.6) reads `code_team_loop_status`; the phone sees the queue
  through the run's sealed mirror (ADR-0130), never these commands.
- `lib.rs` carries four more commands (desktop only), paid for by shortened
  comments: its ceiling does not move.
- Not done here and said: the project's own confirmed checks (lint, type
  check) are not yet run by the loop (`Control::project` is `None`), and the
  window's side of `june://code-team` is C7.6's.

## Addendum 2026-11-30: what the gate of P7 will measure

The gate is paid and runs at the end of the palier. This lot prepares it
(the quote by role, `docs` of the restart scenario in `_pilot/p7-c75/porte/`)
without running it.

## Addendum 2026-11-30: what the independent audit of the first pass changed

An audit of the first pass (note 5.5: one high defect, eleven medium) found
no flaw in the design (rows first, liveness in memory, indexes, fail closed)
and these in its keeping. Each has a test and a mutant.

1. **A verdict answered is read, never asked again (A1).** The judgement of
   every seat (`held` true, false or null, and the calls sent to it) is
   written into the `answered` line with the reply, in the one write that
   counts its cost. `resume_line` has a `Control` branch that settles
   `Held`, `NotHeld` or `Silent` from that judgement alone; a judgement it
   cannot read stops the loop, it is never a silence by default.
2. **The money of the verdict (B1 to B3).** Every seat is priced before
   anything is written. The proof is made first (`Effects::case`), so the line
   reserves the sum, over the seats, of the estimate at that seat's price for
   the call's real length, for as many calls as the seat may make (two: the
   one `completion` makes again on an empty answer is billed too). All the
   seats or none (the floor is the whole sum). A call counts the calls sent
   to each seat at its estimate: a call cut after its send counts whole.
3. **The pilot's question (C1, C2).** `Ask` checks that the card is of this
   mandate and paused, and puts the loop on `answer:<card>`. What hands the
   card back after the answer: the card stays paused, the resume sets the loop
   running and the plan waits for the pilot again (`decision:<card>`), who now
   reads the question and its answer in the log and decides: replan, ask
   again, or stop. A question of the pilot never reopens the builder.
4. **A decision is one conditional transaction (C3 to C5).** Taken at its
   start, it claims the wait (`WHERE status = 'waiting' AND waiting = ?`),
   then makes the cards, retires the card and sets the loop running, or
   stops it, or asks, in the same commit. A cut leaves all or none.
5. **Fragility (D1 to D3).** Writes are `BEGIN IMMEDIATE` and tried again a
   bounded number of times on a busy database; a busy database never fails a
   loop (`Drove::Later`). One drive at a time for a mandate in a process,
   and a refusal for a line this process makes is a wait. A loop that ends
   (failed or stopped) loses its open lines, in the same transaction, so it
   never holds its folder.
6. **Surface and turns (E1 to E6).** The answer of a turn is claimed by one
   conditional write before the free step. **The handshake:** no loop starts,
   and no turn is reserved, until a surface said it listens
   (`code_team_loop_listen`, a lease of 45 s it renews); the first hello after
   a launch drives the loops that waited. A turn handed to the window has a
   deadline (3 h): past it the line is lost and counted, a late report is
   ignored. `finish` replayed after a cut stays harmless as long as it only
   emits an event (E6, to watch when C7.6 puts the global verdict there).

The bench of cuts of the audit (78 scenarios, 18 points) is in the
repository: `orchestrator/cuts.rs` and `scripts/code-team-cuts.py`.

## Addendum 2026-11-30: the team's surface (lot C7.6)

The Team tab of the Code dock (`components/code/team/`), and a read-only
queue on the phone (`components/mobile/screens/code/TeamPhone.tsx`).

- **The surface reads, the orchestrator decides.** The webview holds no
  phase and arms no clock. It reads the rows (`code_team_loop_status`) when it
  mounts, when `june://code-team` or `june://code-team-changed` fires, when
  the window comes back to the front, and after each gesture. The gestures
  are the person's: start, answer the pilot (the answer is recorded, then
  the resume goes through `resume_after_answer`, never around it), replan or
  stop after two retries. A test reads the sources and refuses a timer, a
  phase to go to, or markup built from a model's text.
- **A model's text is text.** A plan, a coder's reply, a criterion's proof
  are shown in a `<pre>` as characters, never as HTML, Markdown or a link;
  long text is cut and opened whole on request.
- **The cost is said before the start.** `code_team_loop_quote` quotes by
  role without writing anything; the start is offered only once the quote is
  on screen and, above the cards' budgets, only with the person's yes. What
  is held for a call in flight and what may have been billed (a lost line) are
  in the view, never recomputed in the webview.
- **Privacy is the catalog's word.** Each role shows what
  `model-privacy.ts` declares for its model, or "Privacy not stated": the
  surface says nothing the operator did not.
- **One contract, three files read by both sides.** The event names and
  command names (`src/lib/code/team-events.json`) and the shapes of a turn, a
  report and the view (`src/lib/code/fixtures/team-*.v1.json`) are read by a
  Rust test (`orchestrator/surface_tests.rs`) and by the TypeScript tests,
  which also read the Rust sources: a name or a field that moves on one side
  only fails on both.
- **The turn is made by the code command line, claimed by its line id.**
  `executor.rs` runs one `subrosa-code run` per turn: the app's own runtime
  under its own jail, guard, egress filter and rules, the role's own model
  (`--model`, checked again against the run's `run.started`: a run on another
  model is an error, never a reply), Plan for the lead and the check author,
  Build for the builder, whose run is resumed (`--resume`) from one task to the
  next. A confidential team refuses a model the operator does not declare
  `e2ee` or `private`. The cost is the run's cumulative cost minus what it had
  before; an incomplete cost is reported as unknown, so the loop counts the
  whole reservation ("maybe billed"). The program is beside the app (or
  `SUBROSA_CODE_BIN`): the bundle does not carry it yet, and without it
  `code_team_turn_ready` says no and the surface offers no start.
- **A window is never believed about its turn (review finding, high).** The
  first version of `code_team_turn` rebuilt the turn from what the window
  sent (task, role, tree, reservation, session). It now takes a line id and
  nothing else: the turn is rebuilt from the registry (the prompt is kept in
  the line's detail), only for an `intended` paid line this process asked
  for, of a loop that is running, and is claimed by one conditional write
  (`detail_json.taken`, pattern E1) so two windows or two calls never make
  one turn. A turn that is not this call's is left alone, and the window
  reports nothing for it.
- **The phone reads a team digest from the run mirror** (migration 096, the
  `team` column, optional like `sandboxed`): status, what it waits for (a
  word), spent against caps, what may have been billed, the tasks and the
  pilot's open question, at most 4 KiB, closed and filtered like the rest of
  the row, and refused whole when it does not pass. The column rides the
  mirror's own version gate (`MIRRORS_SINCE`): a mirror leaves a device only
  once every app of the account reads mirrors, and the first release that
  reads them reads this column, so an older app never sees it; a row from a
  later build (an unknown column or digest version) is set aside whole, never
  half read. The phone answers nothing: the remote gestures of ADR-0130 are
  a message to the run's chat and the approval of a request, neither of which
  is an answer to a task's question, so the question is read on the phone and
  answered on the computer. Answering from the phone would be a new gesture
  kind in C6.3 (a signed answer to a task's open question, claimed by the
  desktop like a phone turn), and is left to its own lot.

Limit, said: the roles' own tool guard (`code::team::guard`, bound by session
in the app's process) is not bound inside the command line's process, which
has its own code service. The roles are held there by the mode (Plan is read
only for the lead and the check author), the jail, the rules and the diff
checks of C7.3 and C7.4 (a diff touching a check or the harness fails the
task). Binding the roles in the command line is a step of its own.

## Addendum 2026-11-30: builders in parallel (lot C7.7)

Tasks whose principal scopes differ may work at once, each in a git worktree
of its own (ADR-0014 addendum of the same date: under the granted folder).
`parallel` is a loop's number of builders at once (1 to 8, set at the start,
migration 097); 0 is the loop above, unchanged. What the lot decides:

1. **A scope is principal, never exclusive.** The schedule
   (`parallel::schedule`, a pure function) starts a card only when its scope
   cannot touch a file an active card's scope may touch (a scope that cannot
   be read as plain places, an empty one, a glob, `..`, `.git`, may touch
   anything and works alone), and a card done but not yet merged still
   counts, so a card starts from what was merged. Leaving the scope is not an
   error: it is seen by the diff, and the card is paused.
2. **A write outside the tree pauses the card.** Before a builder's turn the
   app takes the shadow store's snapshot of the person's folder, of the git
   folder's rules (configuration, hooks, attributes) and of every tree no
   builder works in; after it, the same. Any difference is an `escaped`
   outcome (a new word of the Code phase) and the card is paused with the
   sentence in its log. The marks are in the turn's line, so a restart reads
   them; a parallel builder's line with no marks counts as an escape. What
   the app's own merge wrote in the person's folder is not one. Said limit:
   a write into the tree of a card whose builder is working at the same time
   cannot be told from that builder's own, so it relies on the jail where
   there is one, and two turns that overlap are both suspects of a write in
   the person's folder.
3. **The pilot serializes.** A paused card is replaced by an identical copy
   that waits for another card to be done and merged (`serialize`, a decision
   next to replan, ask and stop: same claim of the wait, same transaction,
   the new card's budget is what the old one had left, no cycle, the cards
   that waited for the old one wait for the copy, the old tree is given up).
   A card that waits for one that failed goes to the pilot, said.
4. **A merge is mechanical, serial, and after the control.** It is made by
   the app's trusted git (`repo_git::on_repository`: no hook, no program of
   the repository's, no global configuration): the tree's work committed on
   its branch by `write-tree` and `commit-tree` (never a hook or a signing
   program), the merge computed by `git merge-tree --write-tree` in the
   object store alone, the paths it touches checked clean in the person's
   tree, the merge commit made, and only then the person's tree moved by
   `read-tree -m -u` (which refuses a path the person changed, before it
   writes) and the branch by a compare-and-set. A conflict, a branch the
   person moved since the loop left it, a dirty path, or a git older than
   2.38 sends the card back to the pilot with nothing written. The card must
   be `done` and its last decision line must say so. One merge at a time in a
   folder: a lock of the process, and a unique index of the database on a
   tree `merging`. The row says `merging`, with the commit it will make,
   before anything of the person's is written; a restart finishes (the
   branch is at the commit, or the tree was moved and the branch not) or
   undoes (nothing was written) the merge, and hands anything else to the
   pilot.
5. **One builder per card and per tree, and the loop's budget holds.** A
   card's builder run is its own, kept within an attempt, never another
   card's; the reservation is the one transaction of every paid call, so N
   builders never reserve past a role's cap or a card's budget; the verdict
   and the check author stay off the builder's family, checked at every step.
   Nothing new starts while a card waits for the pilot: what is live is
   waited for.
6. **Real parallelism is measured on a bench, never promised**
   (`docs/qa/code-parallel-bench.md`): the same tasks run one at a time and
   in parallel, with the pauses, the serializations and the conflicts
   counted; the paid measure belongs to the gate of P7.

The surface (C7.6) shows nothing of the trees yet; the phone's digest is
unchanged. `serialize` rides the existing decision command (`action:
"serialize"`, the other card's id in `text`).

## Addendum 2026-11-30: what the security review of lot C7.7 changed

Three medium defects of the first version of the watch, each with a test
through the loop, the executor and real git, and a mutant:

1. **A write into another tree was seen only in trees nobody worked in.**
   The watch now attributes a change to a turn. Every turn that has a folder
   in a tree writes its tree's snapshot into its line when it ends
   (`treeEnd`), and that is the next link of a chain: the tree must still be
   that when anything looks again, at the next turn of its own card (a
   change made while no turn of its own was open pauses the card before
   anything is asked of it), at the end of any other turn (an idle tree may
   not change at all), and before its merge (`Sent::Changed`). A tree with a
   turn open changes by that turn's own hand, so against another turn only a
   file outside its principal scope counts. Said limit: a write into a live
   neighbour's tree at a place of that neighbour's own scope cannot be told
   from its own; where there is a jail, the jail refuses it. A task that
   writes outside its own principal scope is paused too (the plan's rule).
2. **The check ran after the builder's turns only.** It runs after every
   turn that was handed a prompt to make in a tree of a parallel loop
   (`detail.prompt`), whatever its role: the author of the checks was
   outside it. A line with no marks counts as an escape.
3. **The git folder's print was three names.** It now covers what git reads
   to decide what to run, what to follow and what to ignore, from what the
   app's trusted git already neutralizes or refuses (`repo_git::NEUTRAL`,
   `repo_git::inspect`): the configuration (every key that names a program or
   an include is in the file), `config.worktree`, `HEAD`, `packed-refs`,
   `shallow`, `info/` (ignore rules, attributes, sparse checkout), `hooks/`,
   `objects/info/` (alternates), every ref outside the app's own namespace
   `refs/heads/subrosa/`, and a linked worktree's `HEAD`, `config.worktree`,
   `commondir`, `gitdir` and `locked`. It is taken at the start and kept in
   the marks; the end never decides what was compared, so a turn that
   rewrites `info/exclude` to hide a write is flagged for the rewrite. A tree
   the app's own git made or cleared meanwhile, and the branch a merge of
   the app moved, are not changes.
