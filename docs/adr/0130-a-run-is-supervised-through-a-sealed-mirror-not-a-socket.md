# ADR-0130: A run is supervised through a sealed mirror, not a socket

Date: 2026-11-16. Status: accepted (lot C6.1 of the code plan; C6.2 extends
it by addendum). Builds on
[ADR-0018](0018-ios-background-work-is-durable-rows.md),
[ADR-0049](0049-accounts-synchronise-ciphertext-without-hosting-inference.md),
[ADR-0050](0050-vault-admission-uses-an-out-of-band-secret.md),
[ADR-0108](0108-a-later-deletion-wins-and-what-it-took-can-be-restored.md),
[ADR-0109](0109-changes-arrive-by-waiting-not-polling.md),
[ADR-0110](0110-the-account-keeps-inside-its-quota-and-text-never-waits-for-files.md)
and [ADR-0124](0124-the-code-timeline-observes-and-attributes-every-write-it-never-intercepts.md).

## Context

P6 of the code plan lets a person follow, and later approve, a code run from
the phone while the run works on the Mac (or the NUC, or a VPS: C6.4). The
obvious design is a relay: the desktop opens an outbound connection, a
service forwards the run's events to the phone, the phone answers on the
same channel. That is how a well known coding tool does it, and its relay
reads everything in clear. It also contradicts two decisions of this
repository: the account service never reads what it carries (ADR-0049), and
nothing on the phone may live in a socket or a promise that iOS will freeze
(ADR-0018). The run's own rows (`code_runs`, `code_run_steps`) cannot travel
as they are: they hold the folder's absolute path, the shadow store's tree
names and every file a step touched, and a step's row is written per tool
call.

## Decision

1. **A run has a mirror.** `code_run_mirrors` (migration 088) holds what the
   other devices see of a run: its status, its **phase** (`working`,
   `waiting`, `idle`, `ended`), its title (its chat's, first line), its
   **project** (the folder's last name, never its path), engine, mode,
   model, budget, cost to the cent, step count, the **step digest** and its
   times. The device that runs the run is the only one that writes it
   (`code::mirror::refresh`, called by every writer of `code::runs`), and
   names itself in `device_id`.
2. **It rides an existing encrypted class.** The mirror is one more table of
   the registry (`account::sync_tables`), under the routing class
   `artifact`, the class of other devices' history (`assignment_runs`,
   `daily_brief_cards`). Its revisions are sealed under the vault key with
   the object AAD every revision uses; the service sees an object UUID (the
   run's id without its `run_` prefix), the class and a size. No new class:
   the service's kind allowlist, its quota accounting and every client's
   codec stay as they are.
3. **What the mirror never says.** No absolute path anywhere (`/…`, `~/…`,
   `C:\…`, `file://`, `..`), no token-shaped word (`diagnostics::redact`), no
   diff, no transcript, no file content, no `.env` value. File names in the
   digest are relative to the folder, at most three per step and 120
   characters each; anything else is counted and not named. A title that
   names a path or holds a token is dropped whole rather than cleaned.
   **This fails closed twice**: the writer checks its own row with the
   receiver's check and writes nothing when it would not pass, and a
   receiver refuses (`sync_format_invalid`, the revision parked, the rest of
   the stream moving) any mirror this device's writer could not have made.
4. **Bounded.** The digest names the last 20 steps, at most 8 KiB serialized
   (names go first, then the oldest steps); a whole row is at most 16 KiB
   before sealing. A refresh that changes nothing writes nothing, the cost
   moves by the cent, and the outbox rewrites an unsent snapshot in place,
   so a run costs the journal one revision per pass in which its state
   changed: never one per delta of text, per usage line or per completion.
5. **The phase comes from the run's events.** `phase_after` maps a code
   event to a phase (`turn.started`, `approval.resolved` → working;
   `approval.requested` → waiting; `turn.finished` → idle; `run.finished`
   → ended; every other event, none). The code CLI hands its events to a
   watch whose single writer keeps only the latest phase. The app's chat
   runs report `working` until they end; C6.2 sets `waiting` when it writes
   an approval row.
6. **The phone reads a row and learns of it by the wait.** `code_run_mirrors_list`
   (a shared command) reads the local database. The synchronisation's long
   wait (ADR-0109) wakes the driver when the journal moves, a pass applies
   the mirror, and the pass's `subrosa://sync-updated` event tells the
   screen to read again. Nothing on the phone asks on a clock, and nothing
   long lives in a promise.
7. **A received mirror is history.** No device runs, resumes, approves or
   creates a `code_runs` row because a mirror arrived; `here` tells a screen
   whether this device runs it. Deleting a run on its device deletes its
   mirror (a trigger of migration 088) and the deletion leaves as a
   tombstone like any other (ADR-0108). A run of a temporary chat
   (ADR-0083) has no mirror, and one it had is deleted.

## Consequences

- Measured on the two-device bench (`account::sync_code_runs_tests`, local
  in-memory journal service behind a real socket, sealing real): twenty
  state changes of one run, Mac to phone through the wait, p50 and p95 are
  printed by the test and the test fails above two seconds at p95. That is
  one way; the gate of P6 (an approval's round trip under five seconds at
  p95) is C6.2's to measure.
- A mirror revision costs at most 16 KiB plus the service's 256 bytes. A
  run of two hours with a hundred steps and a few dozen turns costs well
  under two megabytes of journal.
- Runs older than migration 088 have no mirror until their row changes. A
  library bound before 088 sends the mirrors it holds at the next enable
  (`JOINED_LATE`).
- A run's mirror stays `running` forever if its device dies mid-run; the
  phone shows its `updated_at`. Ending it is a decision of the device that
  runs it, never of a receiver.
- The phone sees what the last pass brought, and a suspended phone
  synchronises first on resume (ADR-0109): supervision after 30 minutes
  locked is one pass, not a reconnection.

## Alternatives rejected

- **A relay, or a socket from the phone to the Mac.** Reads in clear, or
  needs an inbound connection and a process iOS freezes. Against ADR-0049
  and ADR-0018.
- **Synchronising `code_runs` and `code_run_steps` as they are.** They hold
  the absolute path and every file name, and a step row per tool call
  multiplies revisions. A projection written by its owner is what other
  devices need and nothing more.
- **A new routing class `code`.** The service would have to learn it, every
  older app would refuse it, and the service would learn which objects are
  code runs. `artifact` already means "another device's history".
- **Diffs and transcripts on the phone.** Quota (ADR-0110) and exposure: the
  conversation already travels as a conversation; a diff summary for review
  is C6.3's, bounded the same way.
- **Polling the mirror from the screen.** ADR-0109 exists so that nothing
  does.
