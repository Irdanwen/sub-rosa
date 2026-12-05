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
