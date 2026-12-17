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
2. **Words only guard, compared through one function.** A place the
   protocol gives does not stand against the words a turn is known to run.
   Both sides of that comparison, and every other comparison of a prompt
   (placing a turn by its words, the ledger's resume, retiring the bubble a
   send left), go through `promptWords` (`agent-chat-runtime.ts`): the words
   the person wrote, whichever side they come from. On the app's side, the
   send adds blocks the transcript hides (attachments, mentions, a skill's
   instructions, an issue report's wrapper, a model's image notice); on
   Hermes' side, the stored prompt loses its context references (`@diff`,
   `@staged`, `@file:`, `@folder:`, `@git:`, `@url:`, with every run of
   blanks folded, as `_remove_reference_tokens` does) and gains their
   "Attached Context", or gains the description of an image read in text
   mode. `promptWords` undoes all of it the same way on both sides, and sets
   accents, case and spacing aside. A property test holds every send path
   against what Hermes 0.19 stores from it (`prompt-words.test.ts`), and a
   replay of each path draws its turn once.
3. **The guard's fallback is decided fetch by fetch, on a proof of order.**
   For one fetch only, a place stands whatever the words when the turn ended
   before that fetch left, no later turn had started by then, and the turn's
   own last words (its `message.complete` text) are stored after the row,
   before any later prompt (Hermes stores a reply before its end). Rows
   alone after the row prove nothing: Hermes can store the next goal's
   prompt and reply before their frames arrive. Without that proof the guard stands, and the
   turn waits for a fetch that can place it: nothing is remembered from one
   fetch to the next. Pass 10's fallback, without the proof, placed a
   finished turn on the next turn's prompt when a fetch already read it.
4. **Frames are held through a resume.** From the new socket to the resume's
   answer, a session's frames are held (`use-session-stream.ts`); a fetch
   that answers meanwhile is settled again when they play, binding no prompt
   (a turn the resume opened may run a prompt that fetch did not hold). The
   wait is `RESUME_PATIENCE_MS` (5 s): past it, the frames play as they came
   and a late answer is dropped.
5. **Every fetch settles through the buffer**, with the mark it left with:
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

Seed 39994 (mode 0, 1 of 40 000, as at pass 7) was of another kind: a
stored reply a fetch in the wait showed went with the next fetch in the
wait, and came back only at the release. Measured again on 2026-12-17, it is
the replay's, not the app's: the helper gave two fetches issued at different
moments, with none between them, the same rank, so the older answer applied
after the newer one. The app numbers every fetch it issues
(`listSessionMessagesOrdered`) and drops that answer. With the helper ranking
fetches as the app does, the seed loses nothing, in every mode and window,
and no other seed of the 50 000 changes; it is pinned at zero.

## Consequences

- The tests are the contract: `chat-live-scenarios.test.ts` (the audits'
  attacks of passes 8, 9 and 10, pinned case by case, every send path
  replayed, the proof of order held case by case), `prompt-words.test.ts`
  (every send path against what Hermes 0.19 stores),
  `chat-live-hooks.test.ts` (the audit's generators, the five seeds
  pinned), `hermes-session-hooks.test.tsx` (the wait's 5 s, both sides) and
  `agent-workspace.test.tsx` (a keeping fetch through a reconnection).
- A resume that names the second of two goals while the first's frames
  arrive after it ends on a wrong screen; Hermes 0.19 never sends it (it
  reads `inflight` under the lock that binds the new socket). Pinned as is.
- Words that name no single prompt (a person sends "ok" again) leave a
  turn to the protocol alone. If a fetch that left after it ended already
  reads the next goal's prompt, the first reply draws twice for the whole
  goal turn, then the screen is right: 24 anomalies in the replay, as at
  pass 9, where the base counts 2. A narrow race, declared as worse than the
  base.
- The proof of order reads content: when the next goal's reply repeats
  the first turn's last words ("Voici." then "Voici. Je continue..."), a
  fetch that left before the goal's starts places the first turn under the
  goal's prompt for one step; the screen ends right (28 anomalies in the
  replay, 64 at pass 9). Two of its conditions, "the turn ended before the
  fetch left" and "stop at a later prompt", show no measured effect: the
  turn's own last words already imply both. They stay, as the order the
  proof states.
- A Hermes that tagged frames with the stored row they show would make the
  placement a lookup, and this ADR would be superseded.
