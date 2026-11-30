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
- **The window's way of making a turn is a seam**
  (`registerTeamTurnExecutor`). Until a Hermes session bound to its role
  (`guard::bind`, `session_create_params`) is registered, the window says it
  cannot make a team turn, offers no start, and reports nothing for a turn it
  did not make (a report counts the reservation as spent). Registering it is
  the first step of the gate of P7.
- **The phone** shows a team only from a digest the run mirror carries, read
  whole or not at all, and answers nothing. The mirror's closed column list
  (ADR-0130) carries no team today: adding one is a wire change behind
  ADR-0110's version gate, not made here. A question of the pilot is read
  on the phone and answered on the computer.
