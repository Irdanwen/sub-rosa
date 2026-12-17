---
status: accepted
date: 2026-12-17
---

# ADR-0180: A live turn is placed by the protocol, and held through a resume

Applies [ADR-0016](0016-session-activity-authority.md) (the runtime owns a
session's activity) to the chat's live frames. Written at the end of the
plan Finition's lot D1 ("the chat no longer erases"), after ten passes and
their audits.

## Context

The chat draws a turn from two sources: the frames the gateway streams, and
the transcript the app fetches. The frames go once the transcript covers
them. Each frame has to be matched to the stored turn it shows, and a wrong
match erases a reply (the frames go, and the stored copy is not there yet)
or draws it twice (the frames stay, next to their stored copy).

Hermes 0.19 gives no id that ties a frame to a stored row: `message.complete`
carries `text`, `status` and `reasoning` only. It writes a goal's prompt,
best effort, just before the turn's first call to the model
(`agent/turn_context.py`), so a fetch between the turn's `message.start`
and that write holds no prompt of it; and it opens a goal's turn with two
`message.start`. After a socket drop, a session sits on a detached transport
until `session.resume` binds it to the new socket, and that answer
(`inflight`) is read under the same lock; frames emitted meanwhile reach the
new socket before the answer.

Matching by words fails on its own: a goal's turns all run the same prompt,
and a resume may word a prompt otherwise than the stored row.

## Decision

1. **A turn is placed by the protocol.** The ledger
   (`src/lib/live-turn-ledger.ts`) numbers turns per connection; a fetch
   carries the mark of where the frames stood when it left; the overlap
   (`src/lib/live-turn-overlap.ts`) places turns from the prompt the app
   sent, then from the fetch's mark, then by the turns of one connection
   being consecutive. Words place a turn only when one stored prompt has
   them.
2. **Words only guard, and the guard fails closed.** A place the protocol
   gives does not stand against the words a turn is known to run (the same
   words, spacing aside), but only while no fetch that left after the turn
   ended has answered: from then on the turn's prompt is stored and the
   protocol's place stands, whatever the words. A resume that words a prompt
   with another accent, case, spacing, or cut short can delay a placement; it
   can never leave a turn unplaced for good.
3. **Frames are held through a resume.** From the new socket to the resume's
   answer, a session's frames are held (`use-session-stream.ts`); a fetch
   that answers meanwhile is settled again when they play, binding no prompt
   (a turn the resume opened may run a prompt that fetch did not hold). The
   wait is `RESUME_PATIENCE_MS` (5 s): past it, the frames play as they came
   and a late answer is dropped.
4. **Every fetch settles through the buffer**, with the mark it left with:
   `refreshHermesSession`, and the fetch a session's selection makes. A fetch
   a chained turn's start asks for (`keepLiveFrames`) settles finished turns
   like any other. No test tells the selection's settling apart: in every
   case built, the other fetches settle the same frames; it goes through
   the buffer so that it cannot take another mark or skip a resume's hold.

## Arbitration of 2026-12-17: the class of seed 511 is accepted as low

Under the audit's attack generator (1 to 3 fetches answering in the resume's
window, a goal's turn whole in the wait), four seeds of 50 000 count more
anomalies than the base: 511, 513, 19989 and 33983. What a person sees: the
goal's reply drawn twice for one round trip of the fetch the release starts
(33 to 57 ms on the release runtime, more under load). Nothing is lost and
the final screen is right.

The plan's pilot accepts it as low: at the same place, the base erases the
start of the next reply, which is worse in kind. Fixing it would need the
held frames to wait for the resume's own fetch, a design change with a
second wait in which a new drop can land, and a replay helper that can play
it. That path is kept as a follow-up if a real trial shows the double.

Seed 39994 (mode 0, 1 of 40 000, as at pass 7) is of another kind and is
pinned with the four: a stored reply a fetch in the wait showed goes with
the next fetch in the wait, whose copy already holds the goal's prompt, and
comes back only at the release: up to 5 s when the resume is slow.

## Consequences

- The tests are the contract: `chat-live-scenarios.test.ts` (the audits'
  attacks of passes 8 and 9, pinned case by case),
  `chat-live-hooks.test.ts` (the audit's generators, the five seeds
  pinned), `hermes-session-hooks.test.tsx` (the wait's 5 s, both sides) and
  `agent-workspace.test.tsx` (a keeping fetch through a reconnection).
- A resume that names the second of two goals while the first's frames
  arrive after it ends on a wrong screen; Hermes 0.19 never sends it (it
  reads `inflight` under the lock that binds the new socket). Pinned as is.
- A Hermes that tagged frames with the stored row they show would make the
  placement a lookup, and this ADR would be superseded.
