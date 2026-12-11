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

Limit, said (lifted by the addendum of 2026-12-01): the roles' own tool guard (`code::team::guard`, bound by session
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

## Addendum 2026-12-01: a team's turn is made in the app's process (lot C7.6, pass 2)

The first pass made each turn by starting the `subrosa-code` program beside
the app. The app bundle does not carry it, so a shipped app could not start a
team. The decision of the pilot, kept: **the program is never added to the
bundle, and a turn is made in the app's own process.**

- **One core, two callers.** `code/cli/run.rs` is split: `run` (the program:
  signals, the data folder's lock, orphans, stdout) and `run_in_app` (the app)
  both end in the same `execute`, the same backend, proxy, runtime, jail,
  guard, budget and events. There is no second engine. The app's call reads
  the lines it would have written (`Capture`) and the executor reads them as
  before (`executor::read`).
- **What a run made in the app does not do.** It does not publish its
  backend as the app's (`local_session::scoped`: a task-local, so only its own
  proxy sends to it; the app's session is neither read nor changed), does not
  tell the code rules which endpoint the process is on, does not reread the
  settings from the disk, does not forget the app's session at its end, and
  does not install signal handlers. Its backend is its own because the
  app's default `/router` rail streams no usage and a budget could meter
  nothing.
- **The cost is the run's, or it is not known.** The ledger
  (`cache_stats`) is the process's. The run's own proxy counts the
  completions it forwarded; if the ledger counted a different number
  (`BudgetMeter::shared`), something else of the app was metered meanwhile
  and the run says its cost is incomplete: the loop counts the whole
  reservation ("maybe billed"). This is conservative, not exact, and is the
  price of a shared ledger. A per-run ledger would remove it and was left out.
- **The runtime is the chat's.** The turn runs on the runtime
  `installed_hermes_runtime` finds (the bundle's, or the managed one at the
  pin); `code_team_turn_ready` is that and the jail (`possible()`), the test a
  chat in Code mode passes. Linux and Windows have no jail, so no team there.
- **The guard is bound.** `HeadlessOptions::team` makes `start_runtime` call
  `guard::mark_team_command` after `apply_env`, and refuse to start a runtime
  it cannot mark. The session is created with `guard::session_create_params`
  (the role's model, fixed there) and bound by `guard::bind` before the first
  prompt; a continuation the runtime forks at a compaction is bound from its
  `session.info` frame (`continuation_of`); a resumed builder session is
  rebound to its new spawn when role, run and model are the same, never to
  another role. Nothing is read from `state.db`. A reading role that tries a
  write is refused by the guard's own journal, not only by the mode.
- **Places.** A runtime of a team's turn counts with the chats' (limit
  `MAX_CODE_RUNTIMES`, 2) and a team holds at most `MAX_TEAM_RUNTIMES` (1):
  one place always stays for a chat. The loop asks before it reserves
  (`Effects::runtime_place`, `Drove::Later`, nothing spent) and the turn takes
  the place under the chats' start lock for its whole length.
- **The turn is still a row (ADR-0018).** The window still hands a line id
  back; the process only carries the run while it lives and a restart reads
  the row as lost and counted. A desktop turn takes no
  `ios_background::BackgroundTask`.
- **Said, not done.** The folder's trust is read from the command line's own
  store, so a team's runtime starts as for a folder not trusted; the project's
  own checks (lint, types) are not run by the loop (`Control::project` is
  `None`); the premise that `council/checks` already started a runtime
  through `headless` was wrong, and `start_runtime` needed the app's runtime
  and a team mark, added here.

## Addendum 2026-12-01: the phone answers the pilot (lot C7.6, pass 2)

This lifts the limit of the 2026-11-30 addendum ("the phone answers nothing").
The team's mirror summary names the open question (`ask.q`, its number in the
card's log), and the phone answers it by a signed gesture of C6.3, with no
second channel: a `phone_answer` tool beside `phone_say` and `phone_stop`, the
same row, the same ECDSA P-256 signature by the approval key, a nonce, an
expiry, and a `call_id` `answer:<card>:<question>` that the hash covers with
the exact text.

- **The desk judges from its own rows.** It reads from the gesture only the
  text and the two numbers. The run is the mandate's, the loop waits for
  `answer:<this card>`, the question is the card's last and has no answer; two
  possible loops for one run is a refusal, never a pick. Then signature,
  nonce (once), expiry and an accepted key, as for every phone turn.
- **It does what the desk's own answer does and nothing more:**
  `cards::append(Answer, Person)`, then `drive::resume_after_answer` with its
  own guards. A replayed, expired, already answered (from the desk or another
  phone), foreign or forged gesture moves nothing, and the phone is told by a
  result line (`answered`, `not_answered:closed|refused|failed`); a replay
  never overwrites the first result.
- **Approving or stopping a team from the phone** is only what C6.3 already
  allows for a run (`phone_say`, `phone_stop`); no new gesture.
- No migration and no new Tauri command.
## Addendum 2026-12-01: the low defects of the confirmation audit (pass 3)

The audit of the second pass found no high or medium defect and five low ones
(N-A to N-E), plus two items of the first audit left open (E3, E6). What
changed, each with a test and a mutant:

1. **The verdict waits for the surface too (N-A).** `seats()` checks that a
   surface listens before it prices, reserves or pays: a window that lost its
   lease while the builder worked leaves a loop that waits (`Drove::Later`),
   nothing reserved, nothing judged.
2. **A report whose step failed is taken again (N-B).** A line left `answered`
   (its answer kept and counted, its free step not made) is taken up by the
   window's next report, under the mandate's hold: the step is made, the loop
   goes on, and nothing is counted twice. A loop that is no longer running
   makes no step.
3. **The bench kills what it says (N-C).** Every scenario of
   `scripts/code-team-cuts.py` fixes one seed, found by trying seeds until the
   first run really dies of SIGKILL at its point, and the run ends with
   `killed == scenarios`. A point with no second pass (a line is lost by one
   restart at a time, a finish happens once) is cut at its first pass, and the
   result says `nth_fallback`. The random scenarios kill at a fraction of the
   measured length of the run. The verifier counts the verdict's calls against
   the verdict lines (I13): the operator writes `JUDGE <line>` before each
   call, and a line asked twice, a call for a line that is not a verdict, or a
   kept judgement nobody asked for is a violation.
4. **The mutants that survived have their tests (N-D).** N12 (a second hello
   renews the lease), N15 (`load_retrying`), N16 (`retrying`), N18 (the fix
   `e79607cb7`: the read after the claim waits a busy database out, tested by
   pausing the report between the claim and the read) and N27 (a loop that ends
   settles its `answered` line).
5. **One window holds the lease, and something goes on after a wait (N-E).**
   - The lease names the window that said hello: the label of the
     `tauri::Window` the command `code_team_loop_listen` ran in; the front sends
     nothing new. A second window, while the first one's lease runs, is refused
     and gets no turn. The paid event leaves by `emit_to` to the holder alone.
     The lease is the app's: every mandate's turns go to the same window.
   - What goes on after `Later` (a busy database) and at the 3 h deadline is
     **the next hello of the surface**, which renews every 15 s. Every drive
     leaves a wake in memory (`surface::Wakes`): now after a `Later`, at the
     deadline of the line after a turn handed out, nothing for a loop that is
     over or waits for a person. A hello takes what is due and drives those
     loops again; the first hello of a launch still drives all of them. The
     wake is a hint and never the truth (ADR-0018): lost with the process, it
     is rebuilt by the sweep of the first hello, and a drive with nothing to do
     changes nothing. A sweep that cannot read the running loops asks for all of
     them. `background::sweep` is unchanged. Rejected: a timer task per loop
     (a bare task holding the work, against ADR-0018) and driving every loop on
     every renewal (a drive per mandate every 15 s for nothing).
6. **The quote (E3)** counts the roles the loop calls: the lead (its work is
   done before the cards) and the objection seat (a proof run, not a call) are
   out of it, 13 % of the volume that was quoted for calls never made. Their
   shares still sit in the caps, which this pass does not touch.
7. **`finish` replayed (E6)** is now tested: cut after its event and made
   again, it says it again, pays nothing and counts nothing twice. It stays
   harmless only while it emits an event: the day the global verdict lives
   there (C7.6), it needs a row of its own.

**For C7.6, the lease as the window reads it.** The call is unchanged,
`code_team_loop_listen(listening: bool)`, and the label is the window's own.
Answer of the holder: `{"listening": true, "leaseSeconds": 45, "window":
"<label>"}`. Answer of another window while the lease runs: `{"listening":
false, "heldBy": "<label>"}`: it renews again at its next beat and takes the
lease the moment the holder's one runs out. `listening: false` answers
`{"listening": false}` and frees the lease only when it comes from the holder.
The event `june://code-team` is sent to the holder only.

## Addendum 2026-12-02: the second pass of lot C7.7 (what the independent audit found)

The audit scored the first pass 6.0 out of 10, with one high defect and one
medium. Each fix below has a test that goes through the loop, the executor and
git with a fake operator, and a mutant that the test kills.

- **A task of more than 2,000 files is refused, never half merged (D1, high).**
  `git status` stops at 2,000 entries and says `truncated`; `commit_work` and
  the dirty-path check of `prepare` took the first 2,000 as the whole, merged
  them, then cleared the tree. Both now refuse: the card is paused, nothing is
  written, the tree is kept, the person reads why. The other callers of the
  panel's status (the panel's own view and the GitHub action) show or use the
  list for a gesture on named paths; `stage` refuses a path the list does not
  hold, so a cut list fails closed there. None merges.
- **A file the person's repository ignores is never written over (D2).** A path
  the merge touches that exists in the person's folder without being in its
  index (an ignored `secrets.local`, a folder where the merge wants a file) is
  a dirty path.
- **A merge driver is never run, and the refusal says so (D7).** A repository
  that names `merge.<x>.driver` is refused before git is asked to merge, with
  the names. A merge git did not compute says git's own words, never "git too
  old" (the trusted git is already 2.40 or later). The merge is also refused
  while `config`, `config.worktree` or `info/attributes` differ from the first
  turn's print (D3).
- **The watch prints the branches of the other cards (D4)**, and says what it
  does not see (see the ADR-0014 addendum of the same date).
- **The sentences of the merge and of the watch go through `tr!`, with named
  arguments, in six languages (D6).**
- **Windows (D5):** a launch with builders in parallel makes its trees or
  is refused in a sentence that names Windows; a test says which.
- **`layout::lands_inside` is deleted (D8):** nothing in production called it.
- **The bench of cuts reaches the creation and the cleanup.** `parallel/cuts.rs`
  and `scripts/code-team-cuts.py trees`: seven named points (a tree's row, its
  git worktree, a merge's three, a cleanup's two) and random instants, a real
  worker killed by SIGKILL, the launch's own restart, the invariants of
  ADR-0018 for trees. A worker that was not killed is a failure. The gate of P7
  runs it.

- **The packed refs are read as git reads them, and rebuilt (review of pass 2).**
  The watch prints `packed-refs` entry by entry (the header, every ref with its
  peeled line, and the order of the refs), refuses what git would read
  otherwise (a ref named twice, a `#` line that is not the header, an orphan
  `^` line, an oid that is not 40 or 64 hexadecimal digits, a carriage return,
  a blank line, no final newline, refs out of order under a `sorted` header,
  bytes that are not UTF-8, a link, a file that is not a plain one or one over
  16 MiB, opened with `O_NOFOLLOW` and `O_NONBLOCK`) and rebuilds the file from
  the print. The refs the app moved itself (noted before the move) and the
  merged branch are left out of BOTH rebuilt files, which must then be the same
  bytes: any other ref added, changed, taken away or moved, and any byte no
  entry shows, is a write. A write into a branch the app moved during the same
  turn cannot be told from the app's own, and is said in `watch.rs`.

## Addendum 2026-12-02: the low defects of the third audit (pass 4)

The third audit closed the lot at 9.6 with four low defects (N-F to N-I) and
one mutant it could not conclude (N41). What changed in the conduct:

1. **A turn that no window could take is kept, not burned (N-I).** When the
   lease runs out between the guard and the send, `Effects::emit` fails with
   `surface::NO_WINDOW`. The line stays `intended` and alive, the request is
   kept in memory (`UNSENT`), and the drive ends `Later`: no `Silent`, no
   attempt spent, nothing counted. The next hello wakes the loop, and the drive
   hands the same request to the new holder before it plans anything else.
   Memory only (ADR-0018): after a restart the sweep loses the line, counted,
   as for any line a process left. Any other failure of the send keeps its old
   outcome, `Silent` at zero cost. A loop that is no longer running, or a line
   no longer `intended`, drops the kept request and sends nothing.
2. **The sending is a trait (N-H).** `wire::Wire` (`send_to`, `broadcast`) has
   the app's implementation (`TauriWire`) and a recording double. `send_turn`
   goes to the holder alone, `send_finish` to the holder or, with none, to all.
   The API of `code_team_loop_listen` and the `Effects` trait are unchanged.
3. **The delivery is tested with a holder that is not "main" and with a change
   of holder (N-G).**
4. **The bench requires every planned death of a chain (N-F).** A scenario
   whose planned deaths did not all happen is a failure. A line is lost by one
   sweep per restart, so `mid_lose_*` is cut once per restart, after a death
   that leaves a line unanswered (after one that keeps the answer, a turn is
   emitted and cut first), and a second pass of those points is the next
   restart. Result: 78 scenarios of 78 cut, 24 chains of 24 with all their
   deaths, 0 violation. Under the strict reading, 8 chains of 24 (not 2) had
   fewer deaths than planned.
5. **N41 (the bench ignores its seed)** is killed by `--find`: the seeds move
   and two replan scenarios are no longer reached.

## Addendum 2026-12-03: the audit of pass 2, answered (lot C7.6, pass 3)

The audit of pass 2 gave 8.0 with three medium defects (D1 to D3), four gaps in
the tests (T1 to T4) and six low ones. What changed in the conduct:

1. **A turn that never started is not a silence (D1).** The window's report
   carries `notStarted` (absent reads `false`, so a window of an older build
   reports as before). The executor says it when the team's place was taken
   between the loop's look and the call, or when the run was refused before it
   went (the data folder's lock, a folder that is not admissible, an
   unreadable invocation); a refusal of the roster's policy (a model that is
   not the role's) is not this and keeps its old reading. The loop then keeps
   the line `intended` and alive and writes the reason on it (`unstarted`, in
   the row): no attempt is spent, nothing is counted, the builder's kept
   session is not touched. The next drive hands the same turn again, rebuilt
   from the rows, once a window listens and a place is free (the `UNSENT`
   path of pass 4, through the same `hand_again`), and takes off the claim of
   the first try so that the window can claim it again. The mark is in the
   rows, so a restart hands the turn again instead of losing it as spent; a
   loop that ends meanwhile settles such a line `silent` at no cost
   (`close_lines_in`), where a turn that really went out and never came back
   is still lost and counted. A place is retried at the next wake; a refusal
   of another kind is retried no sooner than a minute after (`UNSTARTED_RETRY`),
   never on a clock of the window.
2. **The wait for a place is said, with its cause (D2).** The loop notes, in
   memory (ADR-0018), the mandates that wait for a place, and the change of
   that wait (it began, it ended) is told once, by the loop's own event
   (`june://code-team-changed`), from the three places that drive a loop: the
   start, the report and the sweep of a hello. The view carries `waitsFor`
   (`place` with the count of the chats and of the team's turns that hold the
   places, or `start` with the reason of a turn that could not start), and the
   surface says it by `t()` in the six languages, one sentence for another
   turn of a team (a team holds one place of two), one for the chats, one when
   none is free for another reason, one for a refusal before the call. The
   window reads it only on the event, never on a clock.
3. **The cost is the run's (D3).** A run made in the app has a ledger of its
   own (`cache_stats::RunLedger`, a task-local the run's completion proxy
   scopes around what it forwards, and that a streamed completion's tap takes
   when it opens, so its end may be read by another task). What passes through
   the proxy of the run is counted in the process's ledger as before and in the
   run's; nothing else is. The run's budget, usage line, stop sentence and
   "cost incomplete" read the run's ledger (`stats_of`); the command line keeps
   the process's, which is its own. A chat, a summary or a memory extraction
   answered while the team works no longer makes the cost of a turn unknown.
   "Unknown" is again a completion that ended without its usage, or one more
   forwarded than counted. The change touches `carpe_diem/cache_stats.rs` and
   `stream_usage.rs` (small, tested: the ledger's scope, a stream opened in a
   scope and read outside it, a proxy that forwards a metered reply while the
   app meters others) and will pass the merge with `code-int`.
4. **The wiring is tested, not read (T1 to T4).** The cap of the team is fixed
   at one in value and counted by the real taking of places
   (`take_team_place`, under the lock of a chat's start, against live
   runtimes in the real registry); the chats' start is a function of its own
   (`chat_start_admitted`) and `AppEffects` can be built without the app
   (`without_app`) so that what it answers for the places is a test;
   `Effects::runtime_place` has no default, so that no implementation can
   forget it; the mark of a team's command, its refusal when the service did
   not prepare it (`team_mark`), the engine and prompt refusals of
   `run_in_app`, the deadline of a turn (`arm_deadline`, the value 45 minutes)
   are tested by the code that does them. The call of `follow_continuation`
   from the run's frame loop is seen by a counter (tests only) that the real
   runtime's own `session.info` moves, and the bind at the start of a resumed
   run (the audit's N16) is a test on the real runtime: a builder that resumes
   the run of another role on a shared model is refused before its first
   prompt is sent.
5. **The low ones (B1 to B6).** The stray `*.md-e` file is removed (no other
   `*-e` file is tracked). The refusal of a second chat names the team when a
   team's turn holds the place. The guard's registry is forgotten when the loop
   ends (`guard::forget_run` for each run of its lines, at a finish, a stop
   or a failure), not at the end of each turn, because a resumed run must find
   its role bound; a loop that lives keeps its entries. The surface says that
   the team treats the folder as not approved (language servers off, git
   without the folder's own settings), before the start and while it works.
   Reading the app's own answer instead was not done: it changes what a
   team's runtime may run in a folder, which is a decision of its own.
6. **The old client (B2), said as it is.** The digest of a team is read whole or
   not at all: both sides require the exact keys, so a phone that does not know
   `ask.q` finds the digest unreadable when a question is open, and a phone
   that knows it finds a desk's digest without it unreadable too. Neither is
   an "ignored" key. It has no consequence while no published version carries
   the `team` column of a mirror; the first release that does carries both.
7. **Not done, said.** The project's own checks are still not run by the loop
   (decision of the pilot); a team is macOS only; a turn in progress cannot be
   stopped by the person before its deadline; a never-started line that is
   handed again once and refused again waits for the person to stop the team.
   The audit's L248 (the plugin that fails closed) is not on this branch and
   is to be read at the merge with `code-int`.
8. **What was measured (pass 3).** One campaign of mutants on copies made with
   their own targets and no debug information, `june-api` included, each
   lot started by a control without mutation (green). The survivors of the
   audit are replayed and all killed: the cap of one place (P1 is refused by
   the compiler since the test holds a constant assertion, P1b kills it at
   run time), the start lock (P4), the effects' place (P5), the chats' start
   (P6), the team's taking (P7), the mark of the command (G4), the engine and
   the prompt of `run_in_app` (R1, R2), the deadline (R6 and R6b), the follow
   of a continuation from the frame loop (MM5), the bind of a resumed run
   (N16) and the refusal of an unmarkable command (MM6). New mutants: D1a to
   D1j, D2a to D2d, D3a to D3d, D3m, B3, B5, B5b: all killed except D1c (the
   place check of the first loop of `hand_again` is repeated by the second)
   and D1d (`lose_in` does nothing to a line already settled), which are
   equivalent (D3d is killed on the Mac, one test at a time, and survives a run
   of two threads, where another test adds to the process's ledger beside it).
   The tests of the macOS-only module `code_runtime` and the real
   runtime ran on the Mac; the NUC refused its key for a while on
   2026-12-03 (its tooling was being repaired), so the portable mutants went
   to the Mac and the PC. The suite of the NUC ended with a verdict of 0 and two
   unstable tests: one of `timeline`, which this lot does not touch, and the
   test of the run's proxy, red in the suite and green alone because a test
   before it left a secret mark, which it now clears.


## Addendum 2026-12-03: the low defects of the second audit of lot C7.7 (pass 3)

The audit of pass 2 scored 9.2, with no medium or high defect. Each point has a
test that fails on the old code and a mutant that it kills.

- **B1.** The merge-driver pattern and the fingerprint of a link of the git
  folder now have tests of their own: a driver named `my-evil_2`, `x.y`,
  `UPPER-9` or set as `recursive` is refused with the reason `Driver`, and a
  link of `hooks/` pointed elsewhere is a write.
- **B2.** `Sent::Dirty` names paths: the ones git quotes when `read-tree`
  refuses (a file hidden from the status by `assume-unchanged` or
  `skip-worktree`), else every path the merge touches. Never git's text.
- **B3, B4.** `watch.rs` states the true reach of its one limit: the window is
  the writer's whole turn, so a branch of another card that the app moved in
  that turn is covered; the person's branch is excused on any turn in which the
  app merged, and the next merge refuses a branch that moved. The blind spots
  now named: `objects/`, `worktrees/<other>/hooks/` and the files of a linked
  worktree that are not its five rule files. The cleanup of a merged tree says
  in the card's log which ignored FILES the task made and the cleanup erased
  (ignored folders, such as build output, are not listed), in six languages.
- **B5.** The macOS profile of the app's git denies reads outside the
  repository, so a file the configuration includes from outside makes every git
  command fail, and `symbolic-ref --quiet` was read as "no branch". `head_of`
  now tells a detached head (exit 1, nothing said) from git failing, and gives
  git's own words in `code_team_git_unreadable`.
- **B6.** `drive::start` refuses `parallel > 0` at once where the path is
  verbatim on Windows (`trees::verbatim_refusal`). `repo_git::canonical`, which
  strips that prefix, is in `code-int`: after the merge of the stack the
  refusal stays for a path that still is verbatim, and the Windows run must be
  replayed, with the tests of the lot that today skip on Windows (see the pass
  report).
- **B7, limits said.**
  - The merge stays refused while `config`, `config.worktree` or
    `info/attributes` differ from the first turn's print, even when the person
    changed them. What the person reads: "Your repository's configuration or
    attributes are not what they were when the team started (<files>): nothing
    was merged." They restore the files or start the team again.
  - Past 50,000 entries in the git folder the print is refused and the team
    does not run (it fails closed). What the person reads: "Too many files, or
    too deep a folder, to check the tree: the task is paused."

## Addendum 2026-12-03: the audit of pass 3, answered (C7.6 pass 4)

The audit gave 8,6 for one medium defect and its test holes. What was decided:

1. **A run that failed before any completion is a turn that never started
   (M1).** The proxy of a run already counts the completions it forwards;
   `execute` now says that number to the one who made the run in the app
   (`AppHost::forwarded`, read as `AppRun::forwarded`). A run that forwarded
   none, brought no reply and no usage, and says it failed (a runtime that
   does not launch, a backend that does not listen, a jail that does not arm)
   is read as `not_started`: no reprise, no cost, the builder's session kept.
   The rule is closed on the paying side: a run that sent one request is
   never "not started", whatever happened to it after. A run that passed its
   deadline keeps the prudent reading (counted), as before.
2. **The refusals before the departure are tested on the real operator
   (T2).** The data folder that is not admissible (macOS), the data folder's
   lock held, and an invocation the command line's parser refuses.
3. **The roles bound to a loop's runs live through a wait (T1).** A test holds
   a place wait and a turn that did not start with the role still bound.
4. **A report of "not started" is believed once per claim (B1).** The turn is
   made by `run_claimed`, which hands the claim back; `report_turn` takes that
   mark and a duplicate or a late report finds nothing. A new claim clears it.
   It is memory, like what is alive.
5. **The cause is a sentence of the catalog (B4, B6).** `orchestrator::causes`
   reads what a refusal said and gives the three causes the app knows
   (a data folder the agent could rewrite, a data folder in use, a runtime
   that did not start) as literal sentences of the six catalogs; any other
   reason keeps what it said, in English (the limit of `format!` sentences,
   ADR-0047). The surface passes `why` through `t()`, and `parseWait` reads
   `why` as a string only.
6. **A refusal that does not pass is said, and capped (B2).** A data folder
   where the agent can write is `refused`, not a wait: the surface says that
   waiting will not change it, and after three tries the loop settles the
   line silent at no cost and stops, saying why. Nothing else is capped: a
   reason the app does not know is never given up on, since a lock held for
   a long time is a wait.
7. **The process ledger is tested exactly (B5).** `count_on` takes the ledger
   it counts on, so a test reads a ledger of its own and no other test adds to
   it meanwhile (D3d was killed only at one thread).

## Addendum 2026-12-04: the audit of pass 4, answered (C7.6 pass 5)

The audit gave 9,3 with six low defects (B1 to B6) and no medium or high one.
What was decided:

1. **Tries are counted by cause (B1).** A line counts its tries under the
   cause (`tries_folder`, `tries_locked`, `tries_runtime`, `tries_other` in
   its row), not in one counter. Two refusals that pass followed by a refusal
   that does not are one try of the latter: "after three tries" is exact.
2. **The cause is read from exact forms (B2).** `causes::kind_of` reads what
   each refusal begins with: the runtime's readiness error, the run lock's two
   messages, and, for the folder, the message of `checked_data_dir` (it begins
   with the folder and carries one of its three fixed phrases). A word met
   anywhere in a message is no longer a cause, the causes of the run are read
   before the folder, and a runtime error that says "cannot be resolved" is a
   runtime error. A reason is classified on what the row keeps (300 characters):
   a folder path so long that its fixed phrase falls after the cut is read as
   unknown, which is never given up on (the cautious side).
3. **Two turns that spent nothing may burn a reprise, and that stays (B3).**
   - A run that hangs at launch until the 45 minute deadline, having sent
     nothing, keeps the prudent reading (counted, cost unknown). Reading it as
     "not started" would let a runtime that always hangs run forever, a turn of
     45 minutes each, with no bound. The rule of M1 is tested on its whole
     grid, the deadline included (`the_rule_of_m1_is_exactly_one_corner_of_its_grid`).
   - A request the model rejects (a 401, a 429) was sent: it is counted. The
     app cannot know that a rejection was not billed, and the rule is closed on
     the side that pays.
   The rule is therefore: a turn that sent nothing and did not hang does not
   burn a reprise. The brief's wider wording ("a turn that consumed nothing")
   is not kept, and this is why.
4. **A runtime that never launches is bounded (B4).** It is a refusal that
   does not pass in the way that matters: trying again changes nothing. It is
   tried three times (its own counter), then the loop stops and says so
   ("The agent runtime does not start"). The view carries it as `runtime`,
   the surface says that the runtime does not start and that the team stops
   after a few tries, in the six languages. It is not `permanent`: a runtime
   may be repaired, but by the person, so the loop stops and waits for them.
5. **Said once, and readable (B5).** The sentence of the wait says that
   waiting will not change a refusal; the cause says only the cause; the
   sentence the loop stops with says both. A turn the loop gave up on is
   `silent` in the rows but its line carries `neverStarted`, and the surface
   says "Did not start" for it, not "Nothing readable". The phone's digest
   keeps the old word (not changed here).
6. **The audit's tests are adopted (B6).** The defects' tests (B1, B2, no
   longer ignored), the forgetting of the roles after a give-up, the grid of
   M1 and the billed-then-failed run. The tests of the real runtime (a dropped
   connection, a cut stream, a runtime that hangs) are not adopted: they need
   fixture scenarios and a settable deadline in the operator, which this pass
   did not add.

## Addendum 2026-12-04: the audit of pass 5, answered (C7.6 pass 6)

The audit gave 9,4 with five low defects (D1 to D5) and no medium or high one.
What was decided:

1. **A lock that cannot be taken is bounded, and says why (D1).** Every
   refusal to TAKE the run lock (the lock's folder that cannot be made, the lock
   file that cannot be opened, `flock` failing for any reason but "held") now
   begins with one form (`RunLock`'s `LOCK_FAILED`), where only the last of them
   did. The loop reads it as its own cause (`lock`, its own counter
   `tries_lock`), permanent like a folder the agent writes: three tries, then it
   stops with "The team cannot take the lock of its data folder. Check that the
   folder can be written. Waiting will not change that.", in six languages. A
   lock that another run HOLDS is unchanged: a wait, never given up on. The
   stale lock of Windows ("or one crashed") stays a held lock: the team is
   macOS only (`code_runtime::possible`), and the loop cannot judge a stale
   file.
2. **The exact list of what is bounded (D2).** The rows keep the message of a
   refusal and not its code, so the loop can bound only what it recognizes by
   the form of its message. Bounded, each under its own counter, three tries:
   - the folder: the three phrases of `checked_data_dir`;
   - the lock that cannot be taken (`The run lock could not be taken: `);
   - the runtime: `Hermes backend did not become ready: ` (it never answered
     its readiness probe) and `Could not start the agent runtime. ` (its process
     could not be spawned). One counter, one sentence: a runtime that does not
     answer when it is started;
   - the runtime that is not installed (`The agent runtime is not installed in `,
     the message of `headless::runtime_command`, found by the audit of the
     headless pilot, where it was read as unknown and looped: 654 data folders in
     five minutes). Its own cause (`not_installed`), permanent like the folder:
     "The agent runtime is not installed in the team's data folder. Open Sub Rosa
     once so it installs it. Waiting will not change that.", in six languages.

   Never bounded (read as unknown, tried again every minute, at no cost): the
   other failures of `start_runtime` (a configuration or a home that cannot be
   written, the folder's trust refused, a runtime folder that is not a runtime's,
   the network filter not open, the team's guard not set, the jail's profile) and
   everything the app does not recognize. Their messages are free text of
   several origins, and a turn is never given up on a guess. If one of them is
   found to be permanent in practice, it joins the list by its own anchored form,
   with a test and a mutant, not by a wider rule.

   What happens to a cause that is never bounded: it must not loop either. Its
   wait doubles at each try (`causes::unknown_wait`: 1, 2, 4 minutes, up to one
   hour), counted under `tries_other`. A cause that passes (a held lock, a place
   taken) keeps the plain minute. Chosen over a hard stop because an unknown
   cause may be a transient one, and over a fixed wait because a fixed minute is
   still a thousand rows a day. No start error can therefore run without end at
   speed: the known permanent ones stop, the unknown ones slow down.
3. **`neverStarted` is a settled fact (D3).** It is true only for a line
   settled `silent` that carries the mark of a turn that did not start. A line
   that only waits for another try (still open, marked, no outcome) is false: its
   wait is `waitsFor`. A turn that was handed again and then ran has had its mark
   taken off. The contract is written on the Rust reader and the TypeScript
   types, the flag is required (a line without it is not read), and the lab
   fixture passes it.
4. **The phone says the same (D4).** The digest's `outcome` of a task whose last
   turn was given up on is the word `unstarted`, and the phone says "Did not
   start" like the desktop. No key is added to the digest's closed list, so no
   gate of the wire changes; a phone of an older build shows the word as it is.
5. **Tests, the dead field, and the rejected alternative (D5).** The audit's
   tests that kill Q1, Q9 and S2 to S6 are adopted. `Cause.permanent` serves: the
   view's `refused` kind is read from it. The alternative of a ceiling of its own
   for the turns that never started (one counter across all causes, or a maximum
   age of the line) is rejected: a ceiling across causes counts a refusal that
   passes against one that does not, which is what pass 5 (B1) removed, and an age
   would give up on a turn while the person is away from the machine, when the
   loop is not trying at all. A counter per cause is the finer measure, and an
   unknown cause has none by design.

## Addendum 2026-12-03: the shipped teams on models the operator serves (pass 3)

Carpe Diem no longer serves `kimi-k2-7-code` and `grok-build-0-1` (read on
`/api/operator/v1/models` and `/api/operator/pricing` on 2026-12-03), and the
shipped compositions seated the builder, the check author and a verdict seat
on them: `roster` refused with `code_team_model_unavailable`, so no shipped
team started until the person pinned models themselves.

- **Each seat of a shipped composition carries an ordered list of
  candidates**: `models` holds the first, `fallbacks` the others, seat by seat.
  `roster` takes, for an unpinned seat, the first candidate the catalog serves;
  a fallback (never the first candidate) that would share a family the seat
  never runs on, with a seat as it stands or with a seat the person pinned, is
  skipped. A first candidate that is served stays, and a pin on its family is
  refused as it always was: no seat is moved behind the person's back. Where no
  candidate is served the error stays. **A pin is never replaced**: a pinned
  model that is no longer served is the error, said by name.
- **The file is checked against all candidates**: every candidate must have a
  family in the table, and the constraints (the verdict and the check author
  never on the builder's family, the objection never on the check author's)
  must hold between ALL candidates of the roles, so any combination `roster`
  makes is valid. `kimi-k3-1-pro` and `qwen-4-max` joined the family table.
- **The choice** (privacy and code optimization as the public catalog states
  them; prices in US dollars per million tokens, input / output, of the public
  price table of the same day):
  - *Confidential* (every candidate `private`, optimized for code where the
    role writes or judges code):
    lead `zai-org-glm-5-2` 0.77 / 2.42, then `z-ai-glm-5-3` 0.96 / 3.03,
    `deepseek-v4-pro-0813` 0.91 / 2.72;
    builder `kimi-k3-1-pro` 1.10 / 5.50, then `kimi-k3` 2.06 / 10.31,
    `kimi-k2-6` 0.41 / 1.93, `qwen3-coder-480b-a35b-instruct-turbo` 0.19 / 0.83;
    check author `grok-4-7` 1.25 / 3.74, then `grok-4-6`, `grok-4-5` (same
    price), `z-ai-glm-5-3`;
    objection `deepseek-v4-pro` 0.91 / 1.82, then `deepseek-v4-pro-0813`;
    verdict `deepseek-v4-pro` (then `-0813`), `grok-4-7` (then `grok-4-6`,
    `grok-4-5`), `zai-org-glm-5-2` (then `z-ai-glm-5-3`).
  - *Power*: lead `claude-opus-5-5` 2.20 / 11.00, then `claude-opus-5` 2.75 /
    13.75; builder `kimi-k3` 2.06 / 10.31 (private, code), then `kimi-k3-1-pro`,
    `kimi-k2-6`; check author `openai-gpt-53-codex` 0.96 / 7.70, then
    `openai-gpt-55` 2.75 / 16.50, `openai-gpt-54` 1.38 / 8.25; objection
    `claude-sonnet-5-5` 1.10 / 5.50, then `claude-sonnet-5`,
    `claude-sonnet-4-6` 1.65 / 8.25; verdict `claude-sonnet-5-5` (same
    fallbacks), `openai-gpt-56-sol` 2.75 / 16.50 (then `openai-gpt-55`,
    `openai-gpt-54`), `deepseek-v4-pro` (then `-0813`).
  The builder stays in the kimi family it was in, the check author in the grok
  family; no verdict candidate shares the builder's family.
- **Not done, said.** The frozen snapshot of the website
  (`website/src/models/snapshot.json`) still lists the two withdrawn models and
  lacks `kimi-k3-1-pro` and `qwen-4-max`: it is regenerated by
  `pnpm website:models`, which needs a Carpe Diem key. The two withdrawn ids
  stay in the family table, so an old pin still reads as what it was. The tests
  that cited them as the shipped models now cite `kimi-k3`.

## Addendum 2026-12-04: a fallback never lowers the confidentiality (C7.7 pass 4)

The audit of pass 3 scored 9.0 and found one medium defect, latent with today's
catalog: nothing guaranteed that the confidential composition could not fall back
on a model the operator does not declare private. `Roles::parse` accepted a
`claude-opus-5` (anonymized) fallback, `roster` knew no privacy, and only the
session seats (lead, builder, check author) were held to it at each turn
(`executor::held`). The seats of the verdict were asked with no barrier.

- **`roster` receives the privacy of every served model** (`roles::Catalog`: the
  id and what the operator declares, read from the same call that gives the
  ids). In the `confidential` composition a candidate that is not declared
  `private` or `e2ee` is passed over, the first one included, and the next
  candidate is tried. A candidate is private only if the operator says so:
  a model with no declaration is not. Where no candidate is served and private
  the seat is `code_team_model_unavailable`, and its details say why: `reason`
  is `not_private` when a candidate is served but none is private, `not_served`
  when none is served. A pin is held to the same rule in this composition (a pin
  on a model that is not private is refused when it is saved, where the turn
  would have refused it later). An unreadable catalog (empty) stays what it was:
  no seat is judged, and the barriers of the run below hold.
- **The file is held to it.** `PRIVACY_TABLE` (`privacy.json`) freezes what the
  operator declared of every text model on 2026-12-04 (privacy and whether the
  model is optimized for code). `Roles::parse` refuses a file whose confidential
  composition names, first candidate or fallback, a model that table knows as
  not private (`code_team_roles_invalid`, with the seat and the model). A model
  the table does not know passes the file and is held by the live catalog: the
  table can only be older than the catalog, never stricter. A test holds every
  candidate of the shipped file to the table: all private, all known.
- **The seats of the verdict have the barrier of the session seats.** Before
  anything is reserved, `drive::seats` stops the loop (`Flow::Stop`) if one seat
  of a confidential team is not declared private by the effects
  (`Effects::privacy`, whose default declares nothing: an effect that says
  nothing is held closed). The case the seats are sent carries `private_only`,
  and the app's `judge` asks `verdict::held_private` BEFORE EACH CALL. What it
  reads is `AppEffects.privacy`, taken once by `AppEffects::priced`, which each
  report of a turn builds anew: the declaration is fresh per piloting, not per
  call (corrected on 2026-12-04, pass 5, B11: the first wording claimed per call).
  What the barrier at the call holds is the case itself: a model the loop never
  checked, or a case flagged by another caller than the loop. The
  objection seat is not asked by the loop today (C7.3, pass 5): when it is, it
  goes through the same function.
- **The surface says a seat was replaced (B5).** A `Seat` of the roster carries
  `planned`, the model the shipped file seats first, when the seat runs a
  fallback; never for a pinned seat. The start of a team shows it in the six
  languages: "<model> takes this seat: <planned> is not served any more."
- **Why the order of the checks of `power` changed (B6).** A seat's candidates
  are tried in order, and the check author is the seat that writes the tests
  every other seat is judged by. Its first candidate, `openai-gpt-53-codex`
  (anonymized, optimized for code), fell back on `openai-gpt-55` then
  `openai-gpt-54`, which the operator does not mark as optimized for code. At
  equal privacy a model made for code now comes first: `qwen-3-8-max`
  (anonymized, optimized for code, 1.38 / 4.13 dollars per million tokens, the
  cheapest of the three), then the two generalists. It keeps the constraints:
  not the builder's family (kimi), not the objection's (claude). A test holds
  the order: no model optimized for code comes after a generalist in that list.
- **Low defects.** B1: the audit's tests that kill A4, A6 and A8 (the last verdict
  seat's fallback, `any` read as `all` when the pin is on one seat, a list of
  fallbacks longer than the seats) and the shapes of a verbatim path (`V1`) are in
  the suite; the last one is pure, so the PC runs it. B2: past ten ignored
  files the sentence says "and N more". B3: `Sent::Dirty` names every flagged
  path the merge touches (`ls-files -v`: a lower-case tag is `assume-unchanged`,
  `S` is `skip-worktree`), with the ones git quotes, and never a flagged file the
  task does not touch. B4: the help of `--model` and its refusal give `kimi-k3`,
  which the operator serves, and a test reads the example against the table.
- **Not done, said.** `privacy.json` is a copy of the public catalog of one day:
  it is not regenerated by a script (the website's snapshot is, and needs a key),
  and a model added since is "unknown" to the file check. The objection seat has no
  call to hold. A pin that was saved before this change on a model that is not
  private is refused at the next roster, not erased.

## Addendum 2026-12-04: the fifth pass (low defects of the fourth audit)

The fourth audit (9.3 out of 10, no medium or high defect) left low ones. None
changes a decision above; each is closed with a test, and a mutant that the test kills.

- **B9, the property no longer reads the code it tests.** `roles_pass5_tests.rs`
  seats a confidential roster over 40 000 random catalogs (absent models, hostile
  declarations such as `Private`, `private `, `E2EE`, hostile pins) and reads each seated
  model's declaration in the test's own table, never through `Catalog::is_private`.
  A second test serves every candidate with no declaration and demands no roster:
  a model the live catalog is silent about is never read as private from the frozen table.
- **B10, the confidential flag has no open default.** `verdict::Case` keeps
  `private_only` private to its module and is made by `Case::new(system, user,
  private_only)`; `Work` carries the flag the loop knows of the composition, so
  `Effects::case` passes it on rather than inventing one. A literal `Case { .. }`
  elsewhere does not compile, a test reads the sources for one, and the loop still
  stops, before any reservation, on a case whose flag is lower than its team's.
- **B11, no model call outside the barrier.** `orchestrator/pass5_tests.rs` reads the
  non-test sources of `code::team` and fails unless (a) the only call of a model that is
  not a session is `completion_counted` in `AppEffects::judge`, after `held_private`;
  (b) the only `operator.run(` is in `make_turn`, after the turn gate; (c) the only
  `.judge(` is the loop's, after its seat and flag checks. An objection seat wired
  tomorrow without the guard turns this red. The sentence above on the freshness of the
  barrier is corrected.
- **B7, no list is cut without its count.** `parallel/named.rs` is the one way a sentence
  names files: the first N, then "and N more" (one other in the singular), in the six
  languages. The merge sentences (`Conflict`, `Dirty`, `Driver`, and also `Changed` and
  `RulesChanged`), the watch's escapes and the ignored files all use it.
- **B12, "no longer declared private" is not "no longer served".** `Seat` carries
  `plannedReason` (`not_served` or `not_private`) next to `planned`, and the start of a
  team says each in the six languages. The singular of one other file is said as one
  ("et 1 autre", "e un altro"), no longer "et 1 autres".
- **B14, the privacy file is regenerated, not hand-kept.** `scripts/code-team-privacy.mjs`
  rewrites `privacy.json` from the operator's public catalog (a GET, no key; `--check`
  compares, `--from` reads a saved answer). The file now lists in `notServed` the 25 models
  of the family table the catalog does not serve (none is, on 2026-12-04, so none can be
  completed with a declaration), and `privacy_file_covers_every_family_model` holds the
  two files together. The 24 models the catalog serves that the family table does not place
  (for instance `e2ee-kimi-k3-1-pro-p`) are never seated: an unplaced family is refused by
  `check_composition`; adding them is a decision on their family, left to the file's owner.
- **Left to the merge with `feat/code-p7-headless` (B8).** `HeadlessEffects` must implement
  `Effects::privacy` from its own catalog and build its `Case` with `Case::new(.., work.private_only)`.

## Addendum 2026-12-04: the barrier is a type, not a search (C7.7, last pass)

The fifth audit closed the lot at 9.6 out of 10 and left four low defects. None changes a
decision above; the sentence of the previous addendum that called the call-site test a
guarantee is replaced by what follows. A search over text is a check against habit, never a
proof, and the audit showed three ways round it.

- **C1, the paid call needs a token only the barrier makes.**
  `verdict::held_private` no longer returns `Ok(())`: it returns a `Cleared<'model>`, a type
  whose only field is private to `verdict.rs`, with no `Default`, no `Clone` and no `Copy`.
  `council::deliberate::completion_counted`, the one paid call a team makes outside a session,
  takes `&Cleared` and sends to the model the token names, so it cannot be called without the
  barrier and cannot be called for another model than the one the barrier cleared. The plain
  council completion keeps its own private core (`completion_counted_unbarred`). A second
  seat added tomorrow, through a braced import with an alias, a helper outside `team/` or a
  macro, does not compile. The source test stays as a second layer, and now covers the whole
  crate instead of `team/`: it counts, over every non-test source, the files that name
  `completion_counted`, `completion_once` and `completion_counted_unbarred`, so an alias, a
  helper or a macro body, which cannot do without the name, turns it red even if somebody
  widens the signature.
- **C2, `verdict.rs` is no longer exempt, and the flag has no default at the type.** The test
  reads `verdict.rs` too: outside `Case::new` and `held_private` the file writes neither a
  `Case { .. }`, a `Cleared { .. }` nor a `Self { .. }`, and neither type derives or
  implements `Default` (nor `Copy`; `Cleared` is not `Clone` either).
- **C3, `AppEffects::case` is read.** A test reads its body and holds that `Case::new`
  receives `work.private_only` as its last argument, not a constant. Another gap of the same
  kind, found while replaying the mutants (the flag of the `Work` handed to `adopt`, which the
  app does not read yet), is closed by a test that makes the scripted effects record the flag
  of every adoption in a confidential and in a power team.
- **C4, the 25 models the family table keeps and the 24 it ignores are left as they are, and
  that is safe.** `families.json` is a product decision and is not touched here.
  - The 25 (`hy4-preview`, `inkling`, `kimi-k2-7-code` and the like, listed in `notServed` of
    `privacy.json`) are models the operator's catalog no longer serves, mostly the
    predecessors of the 24. A model that is not served is never seated (the roster takes only
    served candidates), and `notServed` records that it carries no declaration, so a
    confidential team cannot read one as private from the frozen table.
  - The 24 (for example `hy4`, `minimax-m3-1-flash`, `deepseek-v4-1-flash-*`, the two
    `e2ee-*`, `amazon-ergo-1-0`) are served but belong to no family. No shipped composition
    names one (a test holds it for `power` and `confidential`), a pin on one is refused
    (`code_team_model_unknown`, an unplaced family), and `Roles::clashes` treats an unplaced
    family as a clash, so the rule "not the same family as the builder" never lets one through
    by default. Both lists fail closed.
  - What adding them would buy is only the right to pin them and the family rule with them.
    It needs the family of the WEIGHTS (a model filed under the wrong family weakens the
    separation rule), which is why it is left to the file's owner.

## Addendum 2026-12-06: builders in parallel under Windows (lot C7.7, the Windows skip lifted)

Until now a launch with builders in parallel was refused under Windows at once
(`code_team_windows_path`), and the tests of C7.7 skipped there. The reason
given was that the git layer kept a verbatim git folder (`\\?\C:\...`). It did
not: since `repo_git::canonical` (ADR-0124, L362) every `Location` the layer
finds is plain wherever the place has a plain name, `Repo::open` included. The
60 reds of the trial without the skip all came from the launch, which refused
the folder the bench had spelled with `std::fs::canonicalize`; the product's
command did the same (`code_team_loop_start`).

- **The loop records a plain path.** The command takes its folder through
  `repo_git::canonical` (`trees::loop_folder`), and `drive::start` writes any
  verbatim spelling plainly where Windows has a plain name for it
  (`trees::plain_tree`, lexical, unchanged on other systems), so a caller that
  hands it `\\?\C:\work` still gets a loop whose paths git takes: the folder,
  every tree's own (`git worktree add -- <path>`) and the git folders found
  from them. A plain path only serves to talk to git; it proves nothing of
  a folder's identity (ADR-0124). Under Unix that identity is the tree's
  device and inode, read by descriptor. Under Windows, on this branch, a
  tree records none (`confined::Root::identity` answers nothing there until
  the `fix/windows-identity` lot is merged): `still_there` then falls back
  to the folder being there, and the cleanup refuses
  (`code_team_clean_unsupported`) rather than erase by a path it cannot
  prove. The identity under Windows arrives with that lot, not with this
  one.
- **What stays refused, by name, at the launch and before anything starts:**
  - a path still verbatim once made plain, or a device path (`\\.\C:\...`,
    `//?/`, `\??\`, anything else that starts with two separators and is
    not a share; `code_team_windows_path`, new sentence): Windows keeps the
    verbatim form only past 260 characters, for a volume with no drive
    letter, or for a name Win32 would read as another place, and git takes
    none of them. The app's command never gives such a path (it goes through
    `repo_git::canonical`); a direct caller of `drive::start` is refused at
    the launch rather than at the first tree;
  - a folder on a network share, in any spelling (`\\server\share`,
    `\\?\UNC\...`; `code_team_windows_share`): the identity of a folder there
    is the server's to give, so the app cannot prove a tree is the one it
    made, and the app's git reads no global configuration where a
    `safe.directory` could admit a share's foreign owner;
  - a task's tree whose deepest file would pass 259 characters, or any
    folder git makes past 247 (the tree's own, and every folder inside it
    that holds a file: git for Windows makes each one under the limit of
    `CreateDirectoryW`), where the repository does not set `core.longpaths`
    to a value git reads as true (`code_team_windows_long_path`, the length
    and the limit in the sentence; `core.longpaths=false` is a refusal).
    Lengths are UTF-16 units, as Windows counts them. The launch reads the
    repository's longest names at `HEAD` for the longest card id; the first
    tree reads them again at the loop's base commit, before its row and
    before git touches the disk, since git would otherwise make half a tree
    and stop at "Filename too long". Once the repository sets
    `core.longpaths`, git makes the tree whole.
  One builder at a time is never refused for any of these.
- **A tree git could not make is given up, by name.** Where a row is
  already `creating` (written by a build that did not measure the folders)
  and git still answers "Filename too long", the row goes `discarded` with
  the named refusal as its reason, and whoever asks for that card's tree
  again gets the same refusal without git being asked: a durable row is
  never left `creating` for a replay to meet the same failure. Git's second
  message is read too: where the task's branch is already there (`-b`
  fails for that), the checkout of the branch is what says "Filename too
  long". The branch `-b` made for the row is removed while it is empty
  (`update-ref -d` with the base as its old value); a branch with a commit
  of its own is kept. Any other failure of `git worktree add` (a lock
  another tree holds, say) keeps the row `creating`, re-driven as ADR-0018
  wants.
- **A path made too long during the turn.** No launch check can see what a
  builder writes: Rust writes a file of 270 characters without trouble, and
  git then cannot stage it. A FOLDER made too long is worse: git's status
  only warns "could not open directory", exits 0 and lists nothing under
  it, so a commit of what it listed would merge part of the work in silence
  (audit of this pass, pass 2, M1). Reading git's error output is not
  enough, so before anything is staged, under Windows and without
  `core.longpaths`, `commit_work` walks the tree itself
  (`trees::too_long_in_tree`, through the standard library, which opens long
  paths) and measures every name in UTF-16 units from the tree's path: a
  folder past 247, a file or a link past 259 (the limits a tree is made
  under, so that what is committed can always be made again as a tree). It
  does not go into `.git`, a folder holding one, or what git ignores (`git
  ls-files --others --ignored --directory`); an empty folder past 247 is
  refused too, the cautious side. `commit_work` then fails whole, with the
  refusal by name (`code_team_windows_long_path`, the name and its length
  in the sentence) and its remedy (`core.longpaths`, or a shorter path);
  git's "Filename too long" at the status or the staging is said the same
  way. Nothing is committed or merged, every file stays where it was
  written and the tree is kept for the pilot.
- **Tests.** The skip of `parallel::tests_support::skip` under Windows is gone
  and the bench spells its folders as the app does; the D5 test now demands
  that the launch starts and the first tree is made on every system. The path
  shapes and the length limit at its edges are pure tables every system runs;
  the launch's plain record, its refusals of a share, of a long verbatim
  path and of a device path, the loop folder's spelling, the long tree
  (refused, then made once `core.longpaths` is set), an inner folder at 252
  refused and at 247 taken, a `creating` row given up by name with its empty
  branch removed, a task's branch already there with a folder too long
  (given up by name, its commit kept), and a file and a folder made too long
  in the turn (refused with nothing committed, then committed whole once
  shorter, an ignored one no refusal) run under Windows. The walk itself and
  a lock on the branch (the row stays `creating`, then the tree is made) run
  on every system. Pure tests hold what the
  audit's mutants showed untested: a verbatim name Win32 would change stays
  verbatim, `core.longpaths=false` refuses, and names are counted in UTF-16
  units. A guard makes the two cleanup tests fail if Windows records a
  folder identity while a tree still has none (they would then check only
  the refusal), and a tripwire fails once Windows records one at all, so the
  merge of `fix/windows-identity` reads both again against the real
  cleanup.

## Addendum 2026-12-10: the walk leaves out only `.git` itself

The audit of the Windows pass (pass 3) proved against the real git, on the
Mac (2.50) and the PC (2.56), that git goes into a folder whose `.git` is no
repository: a file that leads nowhere (a folder copied out of a submodule,
`gitdir: ../../.git/modules/x`) or an empty folder. The walk of 2026-12-06
did not: it left out every folder holding a `.git`, and every name git's
path rules take for `.git` (its case, an invisible character, a trailing
dot), so a folder of 262 under such a folder was neither measured nor
listed by git, and the commit held part of the turn's work in silence.

- **Only the entry named exactly `.git` is left out**, the one git leaves
  out everywhere. A name that only looks like it is measured. A folder
  holding a `.git` is gone into, whatever that `.git` is, unless the index
  holds that folder as a submodule (below); a real repository nested in the
  tree and not held so (a clone the builder made) is measured too, the
  cautious side (git would not commit its files, and such a tree is
  refused already as a path the repository does not list as changed).
- **A submodule of the index is measured, never gone into** (audit of pass
  4, low 1). The first version of this addendum said a nested repository
  was refused already: true of an untracked clone, false of a submodule,
  which the status does not list. A submodule initialised in the tree,
  holding a folder of 262 it ignores itself, had the turn refused although
  git would commit the rest (proved on the PC). Git records only the link
  of a path the index holds with mode `160000` and never commits what the
  folder holds, whatever it holds or ignores. So the walk reads those paths
  from the tree's index (`ls-files -z --stage`), measures the folder itself
  (git makes it) and does not go into it. It is read from git, never
  guessed from a `.git` on the disk: a `.git` the index does not hold as a
  submodule (a file that leads nowhere, a clone) is still gone into, which
  is the correction above. When git cannot list the index, every folder is
  gone into, the cautious side.
- **A link is never followed** (audit of pass 4, low 2). The walk takes an
  entry's kind without following it: a symbolic link, or a junction under
  Windows (which pnpm makes, and which the standard library reports as a
  link), is measured as a file and never gone into, so the walk never
  leaves the tree nor loops. This held already; a test now holds it, where
  the audit's mutant (the walk follows links) was killed only by accident
  under Windows and would have lived on the Mac. On the build PC (Windows
  11, build 26200) a link a user made, a junction or a directory symbolic
  link alike, is not followed: opening through it fails with
  `ERROR_UNTRUSTED_MOUNT_POINT` (448). This is not Windows refusing a
  user's links in general, and not what the desktop app meets: the SSH
  session the build runs in applies the redirection trust policy
  (RedirectionGuard, `ProcessRedirectionTrustPolicy` read as `flags=0x1`,
  enforced) to its whole chain, from the session's `sshd.exe` down to the
  test, and that policy refuses a mount point made by a user who is no
  administrator; the system's own links are followed there (audit probes
  of 2026-12-11; a first probe had read the failure of the call itself as
  a policy of 0). There a walk that tried to follow a link would find
  nothing behind it, so no test on that machine can tell it from one that
  does not; the mutant is killed where links are followed (the Mac,
  Linux), and the test there takes only that refusal.
- **The refusal says whose it is.** Past 247 a folder can still be listed
  and committed by git; the refusal there is Sub Rosa's caution, so that
  what is committed can be made again as a tree. The walk's sentence now
  says Sub Rosa did not commit, and why, with the `core.longpaths` remedy;
  git's own "Filename too long" keeps its sentence ("Git could not
  commit").
- **Tests** (`parallel::tests_pass8`): only `.git` itself is left out (five
  look-alikes named at 248), a folder holding a `.git` file, an empty `.git`
  folder or a repository is measured inside, and an accented folder is
  taken at 247 UTF-16 units and named at 248, on every system; under
  Windows, a folder of 262 under a `.git` that is no repository is refused
  by name with nothing staged, then committed whole once shorter, and a
  repository that sets `core.longpaths` commits a folder of 262 whole.
- **Tests of the lows** (`parallel::tests_pass9`): on every system, a
  folder the index holds as a submodule is measured but not gone into while
  a `.git` next to it that the index does not hold is gone into; against
  the real git, a submodule initialised in the tree is read from the index,
  its ignored folder of 300 holds nothing back, and a false `.git` file and
  an untracked clone are still measured inside; against the real git, a
  submodule taken out of the index (`git rm --cached`) and emptied of its
  `.git`, which git commits as an ordinary folder though HEAD still holds
  the link, is gone into and a path of 300 under it named (the index is
  read, not HEAD); a link to a folder outside
  the tree and a link to the tree itself (symbolic links, and under Windows
  junctions and a directory symbolic link) are not followed, and a link of
  250 is taken as a file.
  Under Windows, the audit's case: a submodule holding a folder of 262 it
  ignores, beside a change of `src/a.rs`, commits `src/a.rs` alone.
  The tests against the real git return early, saying "skipped", where
  the git the app trusts is older than 2.42: on the NUC the app trusts the
  system's `/usr/bin/git` (Debian, 2.39), so they are skipped there in
  silence (the captured output counts them "ok") although the lane has a
  git 2.47. Their proof comes from the Mac and the PC; the NUC runs the
  pure tests and the test of the links.
