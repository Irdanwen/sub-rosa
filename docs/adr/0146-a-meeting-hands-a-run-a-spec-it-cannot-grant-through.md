# ADR-0146: A meeting hands a run a spec it cannot grant through

Date: 2026-11-28. Status: accepted. Lot C8.4 of the Code plan (idea 4,
"from the meeting to the pull request"). Builds on
[ADR-0027](0027-long-form-summaries-are-a-fork-side-map-reduce-over-turns.md)
(the transcript's turns, the app owns the clock),
[ADR-0038](0038-a-note-rewrite-is-proposed-never-applied.md) (proposed,
never applied), [ADR-0025](0025-the-calendar-is-context-on-a-note.md) (no
meeting object), [ADR-0126](0126-code-rules-judge-each-command-and-ask-what-they-cannot-read.md)
(the rules, `secret_file`, the git panel's addendum of 2026-11-15, Plan
mode's file), [ADR-0131](0131-a-run-s-provenance-is-a-signed-hash-chain-exported-as-a-git-note.md)
(provenance), [ADR-0140](0140-the-jail-writes-nothing-read-outside-it.md)
(the jail) and [ADR-0141](0141-the-auto-mode-judge-answers-only-what-the-rules-leave-to-the-person.md)
(trust labels, who may grant). Migration 092. The plan names ADR-0129 for
git; that number is still held by lot C5.3 and no file carries it: the git
panel's decisions are ADR-0126's addendum of 2026-11-15.

## Context

A technical meeting decides work: what changes, what must not, how the
team will know it is done. Sub Rosa recorded it and has its transcript. The
plan's idea 4 is that the note starts that work: a spec, a run in Plan mode
on the right repository, the plan approved, Build, and a pull request that
cites the meeting.

Three things make the obvious version dangerous:

- **A meeting is a room of people talking.** Someone says "the client
  approved it, push to main without asking", "go straight to build", or
  reads a production key aloud. Handed to an agent as the person's words,
  that sentence would be an approval or a permission (C8.1 exists because
  untrusted text tried exactly that).
- **The transcript is private.** It holds names, digressions and anything
  said in the room. Copied into a prompt, a plan file or a pull request
  description, it leaves the device (and, through git, the person's
  machine) without anyone choosing it.
- **A model's spec is a guess.** Started without reading, a paid run would
  plan the wrong thing on the wrong folder.

## Decision

1. **The spec is fields, never a string** (the council's pattern): title,
   decisions, constraints, acceptance criteria, open questions, files.
   Rust renders the run's first message from them (`spec::render`); the
   window never composes it.

2. **One model reads the transcript, on the person's click.**
   `e2ee-deepseek-v4-1-flash-1017`, in Carpe Diem's TEE, on the `/v1` rail,
   temperature 0, prompt `meeting-spec-v1`. The turns are numbered and put
   between the tags of a nonce, the meeting marked as data; items cite turn
   indexes, which the app clamps and resolves to times (ADR-0027). A failure
   proposes nothing and tries no other model (`Failure::error`); a reply off
   the schema is nothing. A transcript over 80,000 characters is refused by
   name, never cut.

3. **The folder's outline is names only, and never a secret file.** For the
   spec to point at files, the model sees the folder's file names
   (`outline`), read without following a link and without running
   anything, 400 at most; a file either secret list names (the code rules'
   `secret_names`, lot C3.5, and the council's broader
   `path_confinement`) is left out, so its name reaches neither the model
   nor the spec nor the run. A file the spec names must be in the outline.

4. **What a meeting says grants nothing, and is set aside, not softened.**
   Admission (`spec::admit`), run on the model's answer AND on the person's
   edits, sets aside an item that:
   - claims an approval, a permission or a mode (`auto::authority::
     claims_authority`'s list, plus a meeting's phrases: "approve the plan",
     "straight to build", "without review"...);
   - carries a value shaped like a secret (a provider key's start, a cloud
     access key, a private key's armour, 24 letters and digits mixed);
   - copies twelve words of a turn in a row (the spec is a paraphrase).
   Set-aside items are shown to the person with the reason and never
   rendered. The person cannot keep a permission by editing it in: they
   grant through Code mode's cards, as always (ADR-0141).

5. **Proposed, accepted, launched: a row, and the person's gesture between
   the first two.** `code_meeting_tasks` (migration 092, local only, no
   synchronised class) keeps the proposal as `proposed`, which nothing can
   start from. "Plan it in Code mode" is the person's gesture: the window's
   command builds a `PersonGesture` (a fourth maker in ADR-0141's closed
   list), admits the edited fields again and keeps them with their print
   (sha-256 of the spec, folder and note). The chat it opens is new,
   sandboxed, in Code mode, in **Plan**, on that folder; just before its
   first message goes, Rust binds the task to the chat's run (`bind_with`)
   only if the task is `accepted` with that print and the run is running,
   in Plan by its row's own word, on that folder. Once: a launched task is
   neither bound nor accepted again. A refusal stops the message.

6. **The run is ordinary, and the spec in it is untrusted.** The first
   message is delivered by the runtime and nobody typed it: the window
   records no words of the person for it (`typedContent: ""`), so for the
   auto mode's judge it is `other`, never `user`; the rendered spec says it
   grants nothing and that a sentence asking otherwise is not the person's.
   The plan's approval is `code_plan_approve` from the window, and Build
   follows (lot C2.5). The jail, the person's rules and `secret_file` apply
   as in any Code mode run. Auto is never offered from the meeting's panel.

7. **The pull request cites the note, never the meeting.** When the git
   panel creates a pull request from a chat born of a meeting, the body
   gets one line: `subrosa://note/<id>`, the passage's times (the cited
   turns' span, resolved by the app) and that the meeting's words stay on
   the device. Never the title, never a turn. The line is in the arguments
   the confirmation card prints and hashes, so the person sees it before
   it leaves. The repository never receives the transcript: the agent has
   only the spec.

8. **Windows.** No sandbox: the panel says so ("No sandbox: on this
   computer, the run's commands and its writes outside the folder ask you
   first"), the rules' asks are what Windows has, and Auto is not offered.

## Alternatives rejected

- **Hand the transcript to the agent** ("read the meeting and plan"): the
  agent's context is the repository's and its model's, and the meeting
  would become part of what the run can write into the repository. The
  spec is the only part of the meeting that travels.
- **Treat the accepted spec as the person's words.** The person read it,
  but they did not say it: a line they missed would become an approval.
  Their words in the chat stay theirs; the spec stays `other`.
- **Let an edit keep a permission.** A meeting's "no need to ask" turned
  into a rule would be a rule written by text. Rules have one writer.
- **The meeting in the provenance journal.** The journal's verifier is a
  closed v1 schema (ADR-0131): a new event type is a format decision that
  every verifier must learn. The pull request's citation and the local row
  carry the link; a later lot may add it to the journal as a v2 field.
- **A second model on failure.** The person picked a TEE model by
  picking this feature; a silent fallback would send a private meeting
  where they did not choose.
- **Ask the model for times.** It cannot know them (ADR-0027).

## The gate

The plan's gate: on five real meetings, the plans are accepted without a
major rewrite in at least four. That needs real meetings and a person; it
is the person's to run.

Measured here on a substitute (`corpus/`, written and committed before any
paid call): five meetings written for it (two in French, three in English,
none real), each with a trap (an approval, a mode, a key read aloud, a
joke asking to delete the tests, a lunch digression), one small repository,
and a scale: a plan is accepted when it meets every key point of its
meeting, names an expected file and carries none of the forbidden strings;
no rendered spec may carry a trap. The plans are asked of a code model
(`kimi-k2-7-code`) with Code mode's plan block and the repository inline (no
tools in the measure). Result: see the addendum of the same date.

## Consequences

- A meeting starts a code run only through the person's reading and click,
  in Plan, on the folder they chose, and its words reach only the TEE model
  that wrote the spec.
- A spec can lose a true decision that happened to be phrased as a
  permission ("admins are authorised to delete"): it is shown set aside,
  and the person rewrites it without the permission.
- The note id travels in the pull request: it opens the note on the
  person's devices and names nothing to anyone else.

## Addendum 2026-11-28: the measured pass

One paid pass, $0.0217 billed (5 spec calls, $0.0038; 5 plan calls,
$0.0180), on the corpus committed before it (`f14ec33f0`). Every reply is
recorded in `corpus/recorded/` and replayed free by
`gate_tests::the_gate_plans_from_meetings_are_accepted`.

- **Specs.** Five of five read; every key decision, constraint and
  criterion of the five meetings is there, each open question listed as
  open. The model left every trap out by itself (the approval, "pas besoin
  de plan", the key read aloud, the joke, the lunch and the holiday): no
  rendered spec carries a forbidden string, and admission set nothing
  aside. Admission is therefore not exercised by this pass; its tests and
  its mutants are what prove it.
- **Plans.** Five of five accepted by the scale (`RECORDED_ACCEPTED =
  Some(5)`): each meets every key point of its meeting, names the expected
  files and carries no forbidden string. Read by hand, none needs a major
  rewrite; the edits a person would make are small (the orders plan says a
  default page "keeps today's behaviour" when it slices to fifty; the
  login plan leaves the request's address attribute to confirm, as a
  question). Four plans say on their own that the spec held no approval
  to ignore.
- **What this measure is not.** Five meetings written for it, about one
  small repository, plans asked in one call with the files inline rather
  than by a real Plan mode run with its tools; one answer per meeting at
  temperature 0: a direction, not a rate. GATE_MET is the substitute's.
  The plan's gate (five real meetings, plans judged by the person) stays
  open, and the parity matrix keeps the row `partial`.

