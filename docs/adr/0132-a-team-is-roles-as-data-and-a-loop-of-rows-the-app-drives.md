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
