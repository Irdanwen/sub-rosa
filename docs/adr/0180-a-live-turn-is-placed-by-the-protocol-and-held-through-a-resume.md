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
   send left), go through `promptWords` (`agent-chat-runtime.ts`). It takes
   off only what one side carries:
   - in the copy Hermes 0.19 stores: its context references (`@diff`,
     `@staged`, `@file:`, `@folder:`, `@git:`, `@url:`), taken out of the
     whole text with every run of blanks folded (`_remove_reference_tokens`,
     done to both sides alike), and the "Attached Context" or warnings it
     adds; the description of an image it reads in text mode
     (`_enrich_with_attached_images`); the hints of images it sends in native
     mode, the mode this app sets for a model that sees: "\n\n[Image
     attached at: <path>]" (or "[Image attached: <url>]") per image, then
     "[screenshot]" per image (`build_native_content_parts`,
     `_flush_messages_to_session_db`), taken off only when there is one
     "[screenshot]" per hint, so a line a person writes stays. The bubble
     takes the native hints off too. Hermes' shapes live in
     `hermes-prompt-shapes.ts`;
   - in what the app submits beyond the words it keeps for the turn: a
     skill's instructions, an issue report's wrapper, a model's image notice.
   The attachment and mention blocks are stored as sent: they stay, and so
   do the person's words and punctuation. Spacing, case and accents are set
   aside.
   A trusted folder's own command in Code mode (`projectCommandSubmission`)
   shows "/review src" and submits the template it expands to, which Hermes
   stores: no comparison of words ties the two. The app keeps what it
   submitted with the turn and its bubble (`sent-prompts.ts`): the bubble
   gives way to a stored copy of what was shown or of what was submitted,
   the ledger reads a resume against what was submitted, and the stored
   copy of an expanded command shows, like the bubble, what the person
   typed (kept for the app's run; after a restart it shows the template, as
   Hermes stored it). A property test holds every send path, native images
   and folder commands included, against what Hermes 0.19 stores
   (`prompt-words.test.ts`), and a replay of each path draws its turn once. The ledger reads a resume's words as
   submitted (`inflight.user`) and compares prompts by containment of their
   `promptWords` (`samePrompt`: a context block may still hold the other),
   where the guard asks for equality.
3. **The guard's fallbacks are decided fetch by fetch, on a proof of order.**
   Both need a turn that ended before that fetch left, with no later turn
   started by then, and its own last words (its `message.complete` text),
   which Hermes stores before the turn ends. Rows alone prove nothing:
   Hermes can store the next goal's prompt and reply before their frames
   arrive, and a reply that ended after the fetch left may be echoed by the
   next turn's.
   - The refused row stands, whatever the words (a resume may word them
     otherwise), when the turn's last words follow it before any later
     prompt.
   - Else the turn takes the stored prompt just before the refused row,
     when that prompt has the turn's words, no other turn holds it, and
     what lies between the two is the turn's own: a tool row with one of its
     calls' ids (`tool_call_id`), or, for a turn without tools, its last
     words as the last stored text there, equal and not merely held (the
     reply of a "Continue." queued after it may quote them). A prompt sent
     again (the same words, or the same once case, accents or a context
     reference are set aside) takes its own place so, a turn that ends with
     no text included. It never takes a later prompt's place: the prompt
     just before the refused row is never newer than the row; a queued
     prompt stored before its frames is refused (unit tests hold each case,
     `live-turn-proof-of-order.test.ts`); and an open turn never moves.
   - Without either, the guard stands and the turn waits for a fetch that
     can place it: nothing is remembered from one fetch to the next. Pass
     10's fallback, without the proof, placed a finished turn on the next
     turn's prompt when a fetch already read it.
4. **Frames are held through a resume.** From the new socket to the resume's
   answer, a session's frames are held (`use-session-stream.ts`); a fetch
   that answers meanwhile is settled again when they play, binding no prompt
   (a turn the resume opened may run a prompt that fetch did not hold). The
   wait is `RESUME_PATIENCE_MS` (5 s): past it, the frames play as they came
   and a late answer is dropped.
5. **Every fetch settles through the buffer**, with the mark it left with:
   `refreshHermesSession`, and the fetch a session's selection makes. A fetch
   a chained turn's start asks for (`keepLiveFrames`) settles finished turns
   like any other. The selection's own settling shows when a person comes
   back to a conversation whose reply no fetch brought yet (a test holds
   it); its mark is the one it left with, as `refreshHermesSession`'s, though
   no case built tells it from the mark at its answer.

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
  attacks and cases of passes 8 to 11, pinned case by case, every send
  path replayed, the proof of order held case by case), `prompt-words.test.ts`
  (every send path against what Hermes 0.19 stores),
  `live-turn-proof-of-order.test.ts` (the proof's conditions on the place
  they give),
  `chat-live-hooks.test.ts` (the audit's generators, the five seeds
  pinned), `hermes-session-hooks.test.tsx` (the wait's 5 s, both sides) and
  `agent-workspace.test.tsx` (a keeping fetch through a reconnection, a
  context reference, a native image and a folder's command drawn once, the
  selection's settling).
- A resume that names the second of two goals while the first's frames
  arrive after it ends on a wrong screen; Hermes 0.19 never sends it (it
  reads `inflight` under the lock that binds the new socket). Pinned as is.
- Words that name no single prompt: the same text sent again, or the same
  once `promptWords` sets case, accents or a context reference aside
  (pass 11 widened the class so, against pass 9). A goal chained after it,
  and a fetch that left after the turn ended already reading the goal's
  prompt, drew the first turn twice for the whole goal turn (24 anomalies in
  the replay; the base 2, pass 9 0 for case and accents). The fallback to
  the prompt just before takes the turn to its own prompt: 0, and 8 where
  Hermes stored the goal's reply too (pass 9 30). Punctuation keeps words
  apart.
- A turn that ends with no text (a tool only) and words sent again, then a
  goal whose prompt and reply Hermes stored before its frames (N4): its
  tool call's id finds its prompt. 8 anomalies in the replay with no fetch
  during the goal turn, 1 with a fetch at every frame (the app polls a
  working session every 2.5 s, in between); the base 9 either way, pass 12
  19 and 5.
- A "Continue." queued while a turn runs, whose prompt and reply Hermes
  stores before the queued turn's frames: the queued prompt is refused to
  the first turn, which draws twice until a fetch places it (16 anomalies,
  as pass 9; the base 6). The screen ends right. Declared as worse than the
  base. A partial copy of a session, which this app never reads (Hermes
  serves the whole transcript), would do the same (26; the base 4).
- The proof of order reads content: when the next goal's reply repeats
  the first turn's last words ("Voici." then "Voici. Je continue..."), a
  fetch that left before the goal's starts places the first turn under the
  goal's prompt for one step; the screen ends right (28 anomalies in the
  replay, 64 at pass 9). Its two quieter conditions, "the turn ended before
  the fetch left" and "stop at a later prompt", show nothing on a replayed
  screen; unit tests hold them on the place they give
  (`live-turn-proof-of-order.test.ts`).
- A Hermes that tagged frames with the stored row they show would make the
  placement a lookup, and this ADR would be superseded.
