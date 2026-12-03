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
3. **What the mirror says, and what it never says.** Each field is made by
   one `safe_*` function of `code::mirror` and admitted only when that
   function leaves it unchanged. A title (its chat's, first line) and a
   project (the folder's last name) are dropped whole, to an empty string,
   when they carry any path mark: any slash or look-alike slash (`/`, `\`,
   fullwidth, division and fraction slashes), any `~`, `$HOME`,
   `%USERPROFILE%` and the like, or `file:`. A file name of the digest is a
   relative path whose every segment is a plain name (not empty, not `.` or
   `..`, not starting with `~`, `$` or `%`, no colon or backslash). A model
   or a tool is a short word over a closed alphabet. Any field that holds
   something credential-shaped is dropped: a phrase that announces one
   (`password`, `secret=`, `api_key`, `Bearer `, `-----BEGIN`…), a provider's
   token prefix at the start of a word (`cdm_`, `ghp_`, `sk-`, `xoxb-`,
   `AKIA`, `AIza`…, so `task-board` is not one), a JSON web token, or a part
   of 24 characters or more mixing digits and letters. Never in it: a diff,
   a transcript, a file's content, a `.env` value. These are filters on
   names, not a guarantee about every way a person can spell a path in a
   title; the title travels with its chat already (sealed, ADR-0049).
   **A received row is untrusted input**: `admit_row` is a closed list (every
   column present, no other; each typed, nullable only where the writer
   writes null; numbers bounded, `step_count` an integer up to ten million,
   dollars up to a million; times RFC 3339 from 2020 to a day from now; a
   running run has no `ended_at` and is not `ended`; each step exactly its
   seven keys, each typed and checked; the digest at most 8 KiB and 20
   steps; the row at most 16 KiB). A mirror naming the receiving device as
   its runner is refused, so none passes for this device's own. A row that
   fails is set aside as an issue and the synchronisation goes on (and,
   beneath it, a row the schema refuses is set aside too, whatever its
   class: addendum of ADR-0109). The writer passes its own row through the
   same check; one it would refuse is written without its title, project
   and names rather than not at all.
4. **Bounded, and coalesced at the write.** The digest covers the last 20
   steps; the newest five name at most three files each. The writer reads
   and writes in one `BEGIN IMMEDIATE` transaction (a phase set while a
   refresh was reading is never written over). A mirror whose status and
   phase did not move is written at most once in 30 seconds
   (`MIN_INTERVAL_SECONDS`): the steps and the cost in between leave
   together with the next write, and nothing is written when nothing
   changed. The cost moves by five cents. No timer is involved: a write
   that is due happens at the next change of the run, and the run's end or
   any phase writes at once.
5. **The phase comes from the run's events.** `phase_after` maps a code
   event to a phase (`turn.started`, `approval.resolved` → working;
   `approval.requested` → waiting; `turn.finished` → idle; `run.finished`
   → ended; every other event, none). The code CLI hands its events to a
   watch whose single writer keeps only the latest phase. The app's chat
   runs report `working` until they end; C6.2 sets `waiting` when it writes
   an approval row. A write that moves the status or the phase wakes the
   synchronisation at once (`account::poke`) instead of waiting for its two
   second tick.
6. **The phone reads a row and learns of it by the wait.** `code_run_mirrors_list`
   (a shared command) reads the local database; a stored row that does not
   decode is left out, never a panic. The synchronisation's long wait
   (ADR-0109) wakes the driver when the journal moves, a pass applies the
   mirror, and the pass's `subrosa://sync-updated` event tells the screen to
   read again. Nothing on the phone asks on a clock, and nothing long lives
   in a promise; a test follows the imports of every module that reads the
   mirrors and refuses a timer or a loop in any of them.
7. **A received mirror is history.** No device runs, resumes, approves or
   creates a `code_runs` row because a mirror arrived. `here` is true only
   when this device holds the run's own `code_runs` row and the mirror
   names it; C6.2 must still not decide anything on it. Deleting a run on
   its device deletes its mirror (a trigger of migration 088) and the
   deletion leaves as a tombstone (ADR-0108), unless no revision of the
   mirror was ever sealed: then its unsent rows go and nothing leaves. A
   run of a temporary chat (ADR-0083) never has a mirror: the mark is kept
   on the run itself (`code_runs.temporary`), set at its creation and
   whenever its chat is seen temporary, so leaving the chat does not lift
   it; a run of the app whose chat cannot be found has none either (fails
   closed). A run of the code CLI has no chat.
8. **Mirrors wait for every app.** An app from before this lot would set
   every mirror revision aside as an issue, one per write of every run.
   Mirrors leave only once every native app of the account, not revoked,
   announces `MIRRORS_SINCE` (1.98.0) on `/api/v1/devices`: the gate of
   ADR-0110 section 5, checked with the compact file format's, every ten
   minutes. While it is closed nothing is queued; when it opens, each run's
   mirror leaves once, as it stands. A release cut before this lot merges
   must not carry that version.

## Consequences

- **Latency, measured with the product's drivers** (`account::sync_code_runs_tests::latency_through_the_products_drivers`:
  the in-memory journal service behind a real socket, sealing real, each
  side's tick at `account::TICK`, the phone's waiter as `account::waiter`
  does it). A step, Mac to phone, waits for the Mac's tick: p50 0.73 s,
  p95 1.91 s. A phase, Mac to phone, wakes the pass at once: p50 20 ms,
  p95 0.79 s. A row written on the phone reaches the Mac after the phone's
  tick: p50 0.49 s, p95 1.68 s. Eight samples each, printed by the test,
  which fails above 1.5 s for a phase and 3 s for a step. An approval's round trip (C6.2) is a phase
  out and a decision back: about 0.79 s plus 1.68 s at p95 today, under
  the five seconds of P6's gate, and C6.2 should wake the phone's pass when
  it writes the decision, as the mirror does, to take the tick out. Not
  measured here: TLS, PostgreSQL and a mobile network, a pass slowed by a
  file transfer, and the phone's IPC to the screen.
- **A run of the code CLI leaves only while the app runs on that machine.**
  The CLI writes the mirror into the app's database and has no driver of
  its own; the app's tick sends it. C6.4 (the CLI as a service on a NUC or
  a VPS, without the app) must give the CLI a driver: the outbox, the tick
  and the wait, with a session of its own.
- **Quota, measured** (`a_two_hour_run_costs_the_journal_a_bounded_number_of_bytes`):
  a simulated run of two hours (1,200 steps, 600 costs, 60 turns, 10
  approvals, one pass per change) costs 252 revisions and 1,173,649 bytes of
  journal (4,657 bytes per revision, ciphertext plus the service's 256).
  The test fails above 2 MiB. The journal is never pruned (ADR-0110 leaves
  compacting history for later): four hours of such work a day costs about
  2.3 MB a day of the account's quota.
- **Metadata the service sees.** The object id is the run's UUIDv7, which
  carries its creation time to the millisecond; the revisions are not
  padded, so their sizes follow the digest; and their cadence draws when a
  person works, to the 30 seconds and the phases. All of it is visible to
  the service, none of it is content.
- Runs older than migration 088 have no mirror until their row changes. A
  library bound before 088 sends the mirrors it holds at the next enable
  (`JOINED_LATE`).
- A run's mirror stays `running` forever if its device dies mid-run; the
  phone shows its `updated_at`. Ending it is a decision of the device that
  runs it, never of a receiver.
- The phone sees what the last pass brought, and a suspended phone
  synchronises first on resume (ADR-0109): supervision after 30 minutes
  locked is one pass, not a reconnection.
- A desktop chat's run has a mirror only once its chat's row carries the
  runtime session (the conversation mirror writes it); until then it has
  none, the safe way to be wrong.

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

## Addendum 2026-11-16: the audit of the lot

An independent audit (5.25/10) found, before the lot merged, that a mirror
the receiver admitted could stop the account's synchronisation (a null in
a `NOT NULL` column), that a refresh could write over a `waiting` phase,
that a temporary chat's run got a mirror once the chat was left, that an
older app would set every mirror revision aside, that the latency
published left out the driver's tick and the quota estimate was not
measured, and that the anti-polling test could be walked around. The
decision above was rewritten in place, since nothing had shipped: section
3 (the closed list, and what the filters are), 4 (one immediate
transaction, the 30 seconds), 5 (the wake on a moved phase), 7 (`here`,
the temporary mark, the tombstone of a mirror never sent), 8 (the version
gate) and the measured consequences. The cause beneath the first finding
is general and is recorded as the addendum of 2026-11-16 to ADR-0109.

## Addendum 2026-11-16: the second audit (pass 3)

The counter-check of the lot (9.0/10) left one medium finding and a few
gaps in the tests; they are closed as follows.

- **The anti-polling test is a closed list, not a hunt for forms.** A
  module that reads the mirrors (reached by an import, a re-export,
  `export *` or a dynamic `import()`, with or without a `.js` extension)
  arms no clock and imports only from another reader, from `react` and
  the two Tauri API modules, or from `src/lib/tauri.ts`, `src/lib/i18n.ts`
  and `src/lib/account-sync-events.ts`, each checked to hold no clock. A
  screen of C6.3 that needs anything else asks for the list to grow, in
  review. The repository's own `wait()` is refused that way.
- **The last state is never held back.** The end of a turn of the app
  (the window tells `code_timeline_turn_ended`) writes the mirror at once
  (`code::mirror::flush`), whatever the interval says, and wakes the pass;
  a phase that moves (an approval asked, a turn of the CLI that ends)
  already did. A run of the app that takes four steps inside the interval
  and falls silent shows four steps of four on the phone.
- **A received time runs at most ten minutes ahead** of the receiving
  device (`MAX_AHEAD_MINUTES`), not a day: a clock a little fast passes, a
  time meant to pin a mirror at the top of a list does not. A device whose
  clock runs more than ten minutes fast sees its mirrors set aside on the
  others until its clock is right and the person retries.
- **The version gate is one constant, tested.** `MIRRORS_SINCE` (1.98.0)
  lives in `account::code_runs` only; a test fails as soon as the package
  is bumped above the release this lot branched from (1.97.1) to a number
  under it, so a release that carries the mirrors under another number
  moves the constant with it. A release numbered 1.98.0 or above that does
  not carry this lot is outside what a test here can see.
- **Latency of a run of the CLI.** The audit measured, with 30 samples,
  that a phase of a run of the CLI (a process without the driver, so
  without the wake) reaches the phone in p50 0.95 s, p95 1.79 s, waiting
  for the app's tick; with the decision's way back (p95 1.95 s at 30
  samples), an approval of such a run costs about 3.8 s at p95 before a
  real network: under P6's five seconds, with less room than for a run of
  the app. C6.2 decides whether the CLI wakes the app's pass.

## Addendum 2026-11-17: an approval is answered from the phone, bound and signed (lot C6.2)

C6.2 lets the person answer, from the phone, what a supervised run waits on.
Migration 085 (`code_approvals`), no new routing class, no new ADR number:
the decision extends this one.

1. **Three rows, one record.** When the runtime waits on the person for a
   call the code rules asked about, the desktop writes an **approval
   request** (`code_approval_requests`): the run, the call's id, the tool,
   a readable summary (the command as the card shows it, every word that
   looks like a credential masked, at most 500 characters), the **binding
   hash**, a nonce of 128 bits drawn here and an expiry by this device's
   clock. The phone answers with an **approval decision**
   (`code_approval_decisions`): the same fields as it received them, the
   choice (`once` or `deny`: "this session" and "always" stay at the desk,
   where the card shows the rule they keep), its device, its key and a
   signature. Its **approval key** travels as `code_approval_keys`. All
   three are tables of the registry under the class `artifact`, sealed
   under the vault key like every row, behind the version gate of section 8
   (`MIRRORS_SINCE`, unchanged): an app that reads no mirror reads no
   approval, and a key enrolled while the gate is shut leaves when it
   opens. That holds only if the release that first reads mirrors also
   reads approvals (1.98.0, the code plan's): a release that carried C6.1
   without C6.2 would set every approval row aside and needs a constant of
   its own. Each received row passes a closed list (every column, no other,
   typed, bounded, 4 KiB, no line break in a framed field, never naming
   the receiving device as its writer) or is set aside (ADR-0109 addendum).
   The desktop also keeps, and never sends, its own **record**
   (`code_approvals`), the verdict on each decision it judged
   (`code_approval_verdicts`) and the nonces that served
   (`code_approval_nonces`).
2. **The binding hash** is the SHA-256, over length-framed parts, of the
   tool, the SHA-256 of the call's full arguments in canonical JSON (the
   plugin computes it from what the runtime hands `pre_tool_call`), and
   each part of the question the rules answered (command, folder, code,
   paths, the process's command). The service records it when the rules
   answer `ask` (`/rules/decide`, a **candidate** held in memory) and the
   record takes it from there: it is what the desk judged, never what a
   row says.
3. **What counts is read where an adversary cannot write.** A decision is
   applied only when, against this desk's record: the request is this
   device's and still open, the run, the call, the binding hash, the nonce
   and the expiry are the record's, this desk's clock is before the
   expiry, the nonce never served, the key is enrolled, not revoked, and of
   the device the decision names, and the ECDSA P-256 signature verifies
   over every field and the account's id (`code::approvals::verify`). Each
   failure is one reason of a closed list, recorded in the verdicts and
   logged; the request stays open at the desk. A refusal never becomes an
   approval: an invalid `deny` is refused like an invalid `once`, and only
   a verified decision is applied. The first valid answer wins: the record
   moves `open` to `claimed` by a conditional update, once.
4. **The key: the Secure Enclave behind Face ID, enrolled through the
   vault.** The account's passkeys are reachable from the app
   (`apple_passkey`), but an assertion verifies only against the public key
   the account service keeps, the one party this design keeps out of the
   decision. So the phone makes its own P-256 key in the Secure Enclave,
   its private use guarded by `kSecAccessControlBiometryCurrentSet` (the
   biometry `LAPolicy` evaluates; a new face or finger voids it;
   accessible only while a passcode is set), and enrolls the public half
   as a sealed row: only a device admitted to the vault (ADR-0050) can
   write one, and a key no row enrolled is refused. A simulator has no
   enclave: its key is a keychain key under the same biometry, enrolled as
   `keychain_biometry`, never as an enclave key. A Mac, and Android for
   now, have no approval key and sign nothing (`code_approval_key_unavailable`).
   Enrolling again revokes the device's earlier key, and any key can be
   revoked by the person (`code_approval_key_revoke`). What ADR-0050 says
   of a revoked device holds here: it keeps the vault root, so it could
   enroll a key; the person's revocation of that key is what closes it.
5. **The turn waits; it is not parked.** The runtime's approval timeout,
   60 seconds by default, becomes 45 minutes (`approvals.timeout: 2700`,
   rendered into the runtime's config from `code::approvals::HERMES_APPROVALS`,
   no Hermes patch), and a request
   expires one minute before, so a decision the desk accepts always finds
   the runtime waiting. Silence is a refusal: at the timeout the runtime
   denies, and the request closes as `expired`. The other road, the turn
   ending and a new one when the decision arrives, was rejected: the new
   turn's call has another id and the agent may not repeat it as it was,
   so the decision would bind nothing, or bind a future call by its
   arguments alone. The price is for every approval of the runtime: a card
   left unanswered at the desk now waits 45 minutes before its refusal,
   not one.
6. **The hand-over is to exactly that wait.** The `subrosa_code` plugin
   listens to the runtime's `pre_approval_request` and
   `post_approval_response` hooks. They fire on the thread that ran
   `pre_tool_call`, right after it, and this pinned build passes them no
   call id, so the call is the one this thread's rules gate asked about
   (the id is used when a build passes it), and only when the approval is
   under the rules' own key. The app opens the request only for a run that
   has a mirror (so never a temporary chat's) and only in its own process
   (`approvals::desk`, installed at launch, where a record left open by an
   earlier launch is closed as `gone`). The plugin takes the runtime's
   entry only when it is the one waiting in its session; with two, which
   is this call's cannot be told and the desk alone answers. A thread of
   the plugin holds `/approvals/await` (20 seconds a time, four at most at
   once) and, given a claimed decision, removes that entry from its
   session's queue under the runtime's lock, sets its result and wakes it:
   never the runtime's "oldest first" `approval.respond`. The desk's card
   carries the request's id and is told it is answered
   (`approval.response`), so a stale card cannot answer the next approval
   of the session. `post_approval_response` reports what the runtime did,
   and the record closes once: by the phone when the runtime applied the
   claimed decision, else by the desk or the expiry, a claimed decision it
   did not apply recorded as refused (`desk_first`). The plugin relies on
   names of the runtime it does not patch (the hooks, `tools.approval`'s
   lock, queues and entries, `tui_gateway.server`'s sessions and emitter);
   when one is missing it leaves the approval to the desk, and the Hermes
   upgrade checklist names them with the test that reads them.
7. **What is not supervised from the phone, said.** Only the code rules'
   asks: the runtime's own dangerous-command approvals (behind an `allow`),
   the checks' and the hooks' asks stay at the desk, and the mirror shows
   the run `waiting` only for the ones it opens. A run of the code CLI,
   Hermes or an external engine (Claude Code, opencode through ACP), keeps
   its standing `--approvals` policy, which answers at once: the CLI
   process installs no desk, so `/approvals/open` answers that the run is
   not supervised, and an ACP permission is decided before anything could
   wait. C6.4 (the CLI as a service, with a driver of its own) is where a
   CLI run can wait for the phone.
8. **The phone's side, for C6.3.** Shared commands, in both handler lists:
   `code_approval_requests_list` (a read of the local database, again on
   `subrosa://sync-updated`, never on a clock: the anti-polling test now
   counts it, and `code_approval_keys_list`, as a read of the mirrors),
   `code_approval_decide` (signs, writes, and wakes the pass at once, off
   the async runtime while Face ID asks), `code_approval_key_enroll`,
   `code_approval_keys_list`, `code_approval_key_revoke`. No screen yet.

**Measured** (`account::sync_code_runs_tests::approvals::an_approval_round_trip_through_the_products_drivers`,
the bench of section 6 with both drivers, 30 samples, the phone answering
as soon as it reads the request): a request reaches the phone in p50 0.33
to 0.38 s, p95 0.83 to 0.98 s (the desk's write wakes its pass); a decision
reaches the runtime's wait in p50 0.02 to 0.19 s, p95 1.0 to 1.1 s (the
phone's write wakes its pass, the desk judges at the end of the pass that
brings it); the round trip is p50 0.81 to 0.94 s, p95 1.02 to 1.74 s over
two runs, under P6's five seconds; the test fails above it. Not measured:
TLS, PostgreSQL, a mobile network, Face ID's own time, and the person.
The thirty minutes of a locked phone are a clock in the tests, not a
phone: a decision at 30 minutes is applied, one past the desk's expiry is
refused. A real iPhone's enclave and Face ID are Morgan's to try; the
tests cover the simulator's build, the desk's verification with keys made
by `p256` and by Security on this Mac (`SecKeyCreateSignature`, in
memory), and the plugin against the pinned runtime's own approval wait.

## Addendum 2026-11-17: the audit of C6.2 (pass 2)

An independent audit (6.5/10) found that `verify` held and what surrounded
it did not. The addendum above is corrected as follows; where it says
otherwise, this one stands.

- **A key counts only once the person accepted it on this desk** (section
  4 above is replaced). Any holder of the vault key can write a key row: a
  device admitted to the vault, and the account site with its vault
  unlocked, whose script the synchronisation's own operator serves. The
  sealed row is therefore a transport, never an authorization. The desk
  lists each key with its fingerprint (the first 128 bits of the SHA-256
  of its public point, eight groups of four hex digits), its device's id
  and the name the device gave; the phone shows the same fingerprint; the person compares
  them and accepts on the Mac (`code_approval_key_accept`, a desktop-only
  Tauri command, declared so in `tests/shared_commands.rs`; the code
  service has no route for it, tested, and the jail writes no file of the
  app's data folder). The acceptance pins the public point and the device
  in `code_approval_key_trust` (migration 085), a table that is not in the
  registry and never travels; `settle` reads the key from there, never
  from the received row, and refuses one never accepted
  (`key_not_accepted`). Nothing is supervised until one key is accepted.
- **The enclave is declared, not proven.** `protection` is what the phone
  says of its key (`declared_protection` in the listing). Proving it would
  take an App Attest attestation, checkable on the Mac against Apple's root
  without any third-party service; not done in this lot. What protects the
  person is their acceptance, not the word.
- **A revocation is monotone and local.** A key ever seen revoked here (by
  the person here, or in a received row, or deleted) is kept revoked in the
  trust table for good; the key row's own trigger refuses to be written
  back alive or with another public point or device, and a received row
  that tries is set aside (ADR-0109 addendum). A revoked key can never be
  accepted again.
- **The 45 minutes are a supervised run's only.** Every runtime renders
  `HERMES_APPROVALS`, the runtime's own wait; only a Code mode run's own
  runtime (C4.1b) started while this desk has an accepted key renders
  `HERMES_APPROVALS_SUPERVISED` (`timeout: 2700`). The plugin sends the
  wait it reads with each open, and the desk refuses to open a request for
  a runtime that would give up before the request expires.
- **No decision goes to an ambiguous wait.** The plugin's correlation is
  this thread's question (call, session, rule), never a lookup by id; a call
  id the runtime made up (`call_` and twelve hex digits, the shape it gives
  a call the provider named not) is never the phone's; nor is an id another
  wait or candidate shares (two sessions), on either side. A decision is
  handed over only while its entry is the ONLY one waiting in its session,
  and the desk's card is told before the wait is released; a card the
  phone answered refuses a click (`This approval was answered on your
  phone.`), since the runtime would take it for the next approval.
- **The phone is shown all that runs, or decides nothing.** Nothing is
  masked or cut any more. A terminal, code or process call is offered with
  its whole text, its folder, the run's folder written `.` and the home
  `~` (never expanded), up to 2,000 characters, every character in a closed
  list (printable ASCII, line break, tab, letters and digits of any
  script). Anything else (longer, credential-shaped, a bidi or zero-width
  character, an absolute path left, an address, a file tool whose content
  would not be shown) is published `desk_only` with no summary: the phone
  says "Decide this one on your Mac." and a decision on it is refused.
- **Nothing waits for a dead runtime.** At launch every record left open
  is closed `gone` and published so (`desk::startup`, tested through it);
  after each pass a record past its expiry and the runtime's last minute
  is closed `expired`, whoever forgot to say so.
- Every case the audit wrote is a test that now refuses: a vault peer's
  key (B1), a revocation a peer writes back (B2, K1), two sessions under
  one id (P1), a second call waiting at the hand-over (P2), the summary
  cases (S1 to S4), a dead wait (D1); and its three surviving mutants each
  have a test that kills them. The round trip measured again with the
  acceptance in place: p50 0.83 s, p95 1.47 s (30 samples). What stays
  open is in `_pilot/suivis.md`: a phone whose clock is wrong is refused in
  silence, the rows grow without retention, the Hermes names are guarded by
  an ignored test, and the bench does not wake a suspended iPhone.
- **The security review of the pass (four medium findings, closed).**
  (1) The run's folder and the home are written short only as a whole path
  component (after the start, a blank, a quote or a separator, and before
  the end, a `/`, a blank or a quote): an occurrence anywhere else (inside a
  word, `acme-confidential` for `acme`) makes the call `desk_only`, never a
  misleading rewrite (`shorten_path`). (2) The fingerprint is 128 bits, and
  a key whose fingerprint another key row also shows is not accepted
  (`code_approval_key_ambiguous`); the listing names each key's device id
  next to it. (3) Blanks stay in view: at most 20 lines, no two empty lines
  in a row, no empty first or last line, an indentation of at most 16, and
  after it no run of more than two spaces or tabs (`blanks_in_view`);
  anything else is `desk_only`. (4) The hand-over tells the desk's card
  first and applies nothing when it cannot: the wait and the card stay
  alive and the desk decides; the entry must still be alone in its session
  when the decision is applied, or the desk's own answer stands.
- **The second security review of the pass (two medium findings,
  closed).** (5) The hand-over is one hold of the runtime's lock, from the
  check that the entry is alone to its removal, the desk's card told inside
  it (the runtime's emitter only writes a frame, and the runtime never
  emits under that lock): nothing can take the entry's place in between,
  and a click on the card in that moment waits, then finds nothing to
  answer. An entry is never left waiting without its card. (6) Blanks are
  counted in columns: a tab is eight and is allowed only in a line's
  indentation (at most 16 columns), anything not ASCII counts two, a line
  is at most 160 columns wide and holds at most 40 blank columns.
- **The pass's mutants.** One campaign of 30 (the audit's E1, M1 to M6,
  its three survivors, the six findings of the two reviews): 26 killed at
  once; the four that survived (a trust row not saying accepted, two
  questions of one id, a file tool carrying text, a row written back alive
  as a fresh insert) each got a test and were killed when replayed. One of
  them was a real gap: the desk's list of questions kept only the last
  session's under a call id, so two sessions' questions of one id were
  never seen together; both are now kept, and both refused.

## Addendum 2026-11-17: the counter-check of C6.2 pass 2 (pass 3)

The counter-check (8.6/10) left one medium finding: the summary's closed
list admitted letters and digits of any script, so a look-alike
(`./sеtup.sh` with a Cyrillic `е`, fullwidth `ｒｍ`), right-to-left words
shown in another order without any control character (`mv אב גד`),
Arabic-Indic digits and alphabetic combining marks (U+0345, U+093F)
reached the phone. **The phone is now shown printable ASCII only** (with the
line break and the indentation's tab, both bounded); any other character
makes the call `desk_only`, on the writer's side and in the receiver's
closed list alike. A device's name, a label beside the fingerprint that
decides nothing, keeps letters of any script.

Migration 085 was rewritten in place across the passes of this lot. No
published build carries it (no tag contains the lot's first commit); a
development library on the build Mac had run its first version. The file
now adds the device name to an older key table (`ALTER TABLE … ADD
COLUMN`, a column already there being the file's own effect), and a test
runs the first version, then the current one, and finds the table, the
trust and the triggers complete. Once a build carrying 085 is published,
the file is frozen: any change is a new migration.


## Addendum 2026-11-18: the CLI as a service on the person's machine (lot C6.4)

C6.4 makes a run of the code CLI supervisable when the CLI runs as a
service on a Mac, a NUC or a VPS of the person's, without a window and
without any inbound connection. No new ADR number: the decision extends
sections 1 to 8 and the C6.2 addendum to a process that is not the app.
Runbook: [docs/runbooks/code-server.md](../runbooks/code-server.md).

1. **`subrosa-code serve` is one process holding three things that must
   share memory**, as the app does: the account's own driver
   (`account::headless`: a pass on a wake, on the long wait of ADR-0109, and
   once a minute), the approvals desk (`desk::install` in this process, so
   the pass that judged a decision wakes the plugin's wait in the same
   memory), and the runs, one at a time (the CLI's run lock), from a queue
   of owner-only files (`subrosa-code submit`). A run is `subrosa-code run`
   in that process, its event lines in the job's own file
   (`cli::sink`). Rejected: a daemon flag on `run` (the work is a machine
   that takes runs, not one run); a driver in a second process (the desk's
   wake is in memory: across processes it would be a poll of the database
   every 20 seconds, past P6's five).
2. **What a restart finds.** A job `queued` starts; one that was `running`
   is closed `interrupted` with its run and its mirror (when no run holds
   the run lock), never run again on its own: a turn already spent money
   and may have run commands, so continuing is the person's
   (`submit --resume`). Section 7 holds: nothing is resumed because of a
   row.
3. **No inbound connection, two named services.** The service listens on
   nothing; a run's servers are the loopback's (tested by listing the
   process's listening sockets, and with `ss -ltnp` on the NUC). At start it
   writes to its journal the two origins it will speak to (the account
   service the library is bound to, Carpe Diem) and refuses to start when
   either is not `https` (a loopback `http` one in a debug build only, as
   the app's `validate_server`). What a run's agent reaches is the run's
   egress proxy under the macOS jail, and anything without one (below).
4. **A server pulls the class `artifact` only** (`synchronize_kind`, a
   closed list of one class, the service's per-filter cursor): approval
   decisions and keys reach it, the person's notes, chats and settings
   never land in its database. The vault root it holds still decrypts them
   (ADR-0050); said in the runbook.
5. **Admission is the existing flow.** Sign-in by device code, then the
   pairing of ADR-0050 (the machine prints the one-use code, an unlocked
   device seals the vault key under it), from the CLI (`account login`,
   `account pair`; the pairing's start and exchange are now pool-based
   functions the Tauri commands wrap). The Carpe Diem key comes down from the
   vault (`account restore-key`, checked on `/credits`) or, for a machine
   without an account, from a systemd credential in `$CREDENTIALS_DIRECTORY`.
   Never an argument, an environment variable or a log line.
6. **Secrets: an owner-only folder, on every Unix.** `keyring` has no Linux
   backend in this build (a headless server has no Secret Service, the
   kernel keyring forgets at reboot), and on a Mac a service of the same
   account would share the app's keychain slots and write over its session
   and key. So a service command installs `code::server::secret_file`: a
   `0700` folder of the data folder, one `0600` file per secret named by a
   hash, written beside then renamed, never through a link, a folder or file
   another user owns or may read refused. Before it opens, Linux refuses
   every secret rather than fall back to `keyring`'s in-memory mock. Not
   encrypted: the disk's encryption is the answer at rest.
7. **A run of the service waits on the phone exactly as a run of the app.**
   Its runtime renders `HERMES_APPROVALS_SUPERVISED` when the process holds
   the desk and the desk has an accepted key; the plugin opens the request
   as before and gives the runtime's waiting entry the record's id; the CLI
   sees the runtime's `approval.request` and leaves it to the phone only
   when that request's own id is a record of this run, `open` or `claimed`
   (`desk::phone_record`: never the run's latest record, never another
   run's, never `desk_only`; the lot's security review found that the first
   version took the run's latest open record, which could hand a decision
   to the wrong call when two waited); a command request the policy
   answers waits while a phone's entry waits in the session, since the
   runtime's `approval.respond` resolves the session's oldest entry;
   the phone's decision, verified by the unchanged `verify`/`settle`, is
   handed over by the plugin, and the CLI reports `approval.resolved` with
   `by: "phone"` (a new value of the event contract, accepted by the
   TypeScript validator). A `desk_only` request, or one the rules did not
   ask, is answered by the run's `--approvals` policy: a server has no desk,
   and the phone says so. A plain `subrosa-code run` installs no desk and
   keeps its policy, as before.
8. **The key is accepted at the machine's terminal** (`approvals accept`,
   standard input must be a terminal): the fingerprint is shown with four of
   its eight groups hidden, at places drawn at that moment, and the person
   types those four as the phone shows them; then the desk's own `accept`
   pins it in the trust table that never travels. Typing what the phone
   shows, at hidden places, is the comparison C6.2's pass 3 asked for (L2).
9. **Linux has no jail here.** Seatbelt is macOS; this build has no
   bubblewrap or Landlock jail. On a machine without one, `serve` runs
   nothing unless started with `--unsandboxed-runs`; such a run is labelled
   (`sandboxed: false` on its `run.started`, and `code_runs.sandboxed` and
   the mirror's `sandboxed` = 0, migration 089, provisional number of the
   lot), the code rules ask about all that they allow only under a jail,
   plan mode is refused, and there is no auto mode. Its agent has the
   service user's rights, the secret store and the library included, and an
   unfiltered network. The mirror's closed list admits `sandboxed` as 1, 0
   or null and nothing else; a row without the column is refused like any.
10. **External engines are not answered from the phone in this lot.** Their
    permission requests do pass through the ACP client of C4.3, but it
    decides them at once (rules, then the standing policy); a wait on the
    desk there is a follow-up. They run only under the macOS jail.

**The trial** (2026-11-18, on the NUC, debug build, played model, fake
journal service on the build Mac reached by an SSH tunnel the Mac opened):
sign-in, pairing, acceptance (wrong groups and a pipe refused), a run whose
`git init` the phone approved, received by the run 0.3 to 0.6 s after the
request was written, and a `SIGKILL` of the unit mid-run closed as
`interrupted` on the phone after the restart. Listening sockets: loopback
only; after uninstalling, the NUC's `ss -ltnp` is what it was. The journal
service saw `artifact` revisions only, no path, no key. The two-hour run
followed and approved from a real iPhone remains to be done with a real key
and account (Morgan).

**The lot's mutants** (one campaign, 15, on the worktree with the original
kept aside): a server listening beyond the loopback, a secret written
readable by others, the owner check skipped, a key accepted from a pipe,
the groups not compared, a run without a sandbox shown jailed, an
unsandboxed run started without consent, the run's latest record taken for
the request's own (the security review's finding), another run's record, a
`desk_only` record left to the phone, a policy answer given while the
phone's entry waits, another kind of question left to the phone, any class
pulled: 13 killed at once. Two survived (a plain run treated as supervised,
the service's key read from the environment a one-off run uses); each got a
test and was killed when replayed.

## Addendum 2026-11-18: the audit of C6.4 (pass 2)

An independent audit (6.8/10) found that the core held (no listening port
beyond the loopback, the key in no file but its own, a clean restart) and
that three promises of the addendum above did not. Where this addendum says
otherwise, it stands.

- **The sandbox mark is written with the run, before its first tool, its
  mirror forced out** (item 9 above is corrected). It used to be set after
  the timeline attached, through a refresh the mirror's 30 seconds held
  back: the phone saw "unknown" for a whole run, and never anything when
  the timeline failed. Every run of the CLI now writes its row
  (`cli::timeline::register`: the row, `running`, `sandboxed`, a forced
  `mirror::flush`, its phases followed) before its first turn, whether or
  not the timeline attaches; a run whose row or mark cannot be written does
  not start. An engine run (ACP) writes it too (it runs only jailed). The
  screens of C6.3 do not show the mark yet: the run's screen and the
  approval card ("Without a sandbox: the agent has the service's rights on
  this machine") come once C6.3 is merged, with a test that reads them.
- **Absent is unknown, on the wire.** `sandboxed` is the one optional column
  of a mirror (`mirror::OPTIONAL_COLUMNS`, a closed list of one): a row
  without it (a writer of C6.1 to C6.3) is admitted and read as unknown,
  never as jailed; 0, 1 or null otherwise, nothing else. The reverse cannot
  be made true afterwards: a receiver of C6.1 to C6.3 refuses a row that
  carries the column. It is safe because no release carries any of them:
  **C6.1, C6.2, C6.3 and C6.4 ship together in 1.98.0** (`MIRRORS_SINCE`),
  and a test freezes the columns the first lots required, so a later column
  must be optional or move the version gate.
- **The service never uses the app's folder** (item 1 above is completed).
  Without `--data-dir` a service command uses its own folder,
  `xyz.carpediem.subrosa.code-server` (`-dev.code-server` in a debug build)
  under the platform's data folder. Any folder named after the app
  (`xyz.carpediem.subrosa…` and not one of those two names, as given or as
  its links resolve) is refused with a sentence, and so is a folder that
  already holds files without the service's mark (`subrosa-code-service`,
  written when the service takes an empty folder): an app's library under
  any name is never opened, so `serve` closes none of its approvals,
  `account login` never rewrites its device and `logout` never stops its
  synchronisation (tested on the audit's simulated library, with a
  mutant). A service also reads its runs' configuration from its own folder,
  never the app's.
- **What the mark is worth on Linux** (item 9 above is corrected). Without
  a jail, the agent of a run has the service user's rights: it can rewrite
  the database (the mark included), read the secret store (the Carpe Diem
  key and the vault root) and forge a sealed row. On such a machine the
  mark is the machine's own word, which its agent can rewrite: a warning to
  the person, never a guarantee to rely on. The acceptance of a key "at the
  terminal" is the same: what guards it is the person comparing with the
  phone, since on Linux without a jail the agent can write the trust table
  itself. **Running the runs as a second Unix user was not done**: the
  service would need the right to change user (running as root, or a
  privileged helper, or a polkit rule for `systemd-run`), which hands more
  to whoever takes the service than the separation takes from the agent.
  The right answer is a jail for Linux (bubblewrap: the run's folder alone
  writable, the service's folder hidden, the network through the run's
  proxy), recorded as a follow-up for Morgan.
- **What the tests now hold that only the trial held**: the server's pass
  itself pulls the class `artifact` alone (`headless::pass_with`, the pass
  without its keyring reads); a restart closes the runs a gone process left
  running, and nothing while a run holds the lock; the real binary refuses
  a key whose answer comes from a pipe while its stdout and stderr are a
  terminal, saying so, and accepts nothing.
- Lower findings closed: the folder is made with the umask of 0077 set
  before anything is made; the unit gains `LimitCORE=0`, `ProtectProc`,
  `PrivateDevices`, an empty capability set, `RestrictNamespaces`,
  `RestrictSUIDSGID` and the `@system-service` filter, loses `AF_NETLINK`,
  and its uninstall removes `/etc/subrosa-code`; the runbook shows
  `--prompt-file`; the 27 GTK and WebKit libraries are named a debt; the
  service is Unix only (a Windows build has no `serve`). The others are in
  `_pilot/suivis.md`.

**Counter-check of pass 2 (9.0/10).** The promise "a run whose mark cannot
be written does not start" now has its test (a database that refuses the
mark makes `register` fail; the mutant that ignores the failure is killed).
The service's mark (`subrosa-code-service`) guards against a mistake, not
against the person: anyone who can write the folder, the person included,
can put it on a folder of their choice, and the service then uses it. That
is the intended perimeter: the mark keeps the service off the app's library
by default and by accident, never against the user who owns both.

## Addendum 2026-11-17: the phone's screens, and speaking to the run (lot C6.3)

C6.3 gives the phone its screens and lets the person talk to a run from it.
No migration and no new routing class: the tables of C6.2 carry everything,
and no new ADR number, the decision extends this one.

1. **The screens read, and wait.** `src/components/mobile/screens/code/`
   lists the runs other devices run (`code_run_mirrors_list`), shows one
   (phase, cost, the step digest as the diff's summary: each step's tool and
   the files it names; the diff itself stays on the Mac), its approval
   requests (the summary of C6.2 whole, "Approve with Face ID" and "Refuse";
   a `desk_only` call says "Decide this one on your Mac." and offers no
   button), and the approval keys (this phone's fingerprint large, in two
   lines of four groups; enrolment; revocation of any key, the follow-up of
   C6.2). Every read is on mount and on `subrosa://sync-updated`. The
   anti-polling test's closed list grows by exactly four entries, each
   checked to hold no clock: `src/lib/errors.ts`, `StackHeader.tsx`,
   `ui/EmptyState.tsx` and the package `central-icons/IconMicrophone`; and
   by a closed list of **shell mounts**: `MobileApp.tsx` may mount
   `CodeRoute` and `AccountSettingsSection.tsx` may mount
   `CodeApprovalKeysCard` without becoming readers, while every mention of
   the component is a self-closing element whose props are plain names (no
   call, no arrow, no spread, no `key`); anything else makes the shell a
   reader, judged. Tested, with a mutant for each form. The desk had no
   screen for C6.2's acceptance: `CodeApprovalKeysCard` (Settings, Account,
   desktop only) shows each phone key's fingerprint and accepts it after the
   person confirms the phone shows the same.
2. **A phone turn is judged like a decision.** An instruction (or a stop)
   is a row of `code_approval_requests` the PHONE authors (`rule` =
   `phone`, the text in `summary`, a nonce it drew, an expiry ten minutes
   away), signed at once by `approvals::decide` with the approval key: the
   decision's `args_sha256` is `phone::turn_hash` of the tool, the run, the
   call id and the exact text. `approvals::desk::settle` judges it with
   `approvals::verify`, against a record the desk builds from its OWN facts
   (`phone::desk::turn_pending`): the run is one of this desk's, mirrored as
   this device's and running; the hash is recomputed from the text it will
   hand over (the row's own hash is never read); the row's author is the
   decision's device; the expiry is in the future and at most ten minutes
   (and the clock margin) away. The record is written closed by a
   conditional insert (`record_turn`), the nonce enters the ledger: a turn
   serves once. A turn whose signature failed on the phone is deleted there,
   never sent unsigned; an unsigned, replayed, altered (text, tool, run,
   author) or late turn is refused, journaled, and never reaches the run. A
   turn for another desk's run is that desk's (`unknown_request`, silent).
3. **The run states its intent before it acts.** An accepted instruction
   puts its run under a **hold** (memory of the desk's process): the code
   service answers every tool of the run before its mode and its rules
   (`phone::desk::hold_gate`): the reads pass, everything else is refused
   with a message asking for the intent. The instruction is handed to the
   run marked `[From your phone · <short id>]`, asking for two lines,
   `Intent:` and `Files:`, then the end of the turn. The plugin's
   `post_llm_call` hook (`/turn/end`) now carries the head of the turn's user
   message and its reply, bounded (400 and 4,000 characters); the desk reads
   them only for the held turn (its user message carries the short id): the
   reply is parsed (`phone::parse_intent`: the sentence, at most 300
   characters, and at most twelve plain relative files, else nothing) and
   published as an ordinary approval request (`tool` = `intent`), `open`
   with the summary the phone is shown, or `desk_only` when any part cannot
   be shown whole. The phone confirms it (`once`) or corrects it (`deny`)
   with the C6.2 decision, judged by the unchanged path; a confirmation
   lifts the hold and hands the run "Confirmed on the phone. Go ahead with
   what you stated, and only that."; a correction lifts it and says nothing.
   Only the intent of the hold that stands lifts it. **Silence is a
   refusal**: a hold past 45 minutes, or whose intent closed without the
   phone, stops the run's turn (`session.interrupt`, as the guard does) and
   lifts. Not enforced: that the run, once confirmed, touches only the files
   it named.
4. **A stop** (touched, or a dictated "stop" while the run works: a closed
   list of words in six languages, alone or with a courtesy) is a signed
   phone turn too; accepted, it lifts the hold and interrupts the turn.
5. **Handed over as the person's turn, marked.** `prompt.submit` sent on a
   connection other than the window's moves the session's stream to it (the
   runtime rebinds `session["transport"]`), and the desk's chat would stop
   showing the turn live. So the desk offers the turn to the window
   (`subrosa://code-phone-turn`); the window, when it holds the chat, takes
   it (`code_phone_turn_claim`, desktop only) and submits it on its own
   connection, under a line "From your phone"; past three seconds the desk's
   process submits it through the app's gateway client. One side, once. An
   approval answered on the phone also leaves the line "Approved (Refused)
   on your phone." in the desk's chat. Nothing else on the desk changed.
6. **Two notifications, and what a locked phone gets.** After each pass on
   the phone, the mirrors before and after are compared: a run that started
   waiting ("Waiting for your answer.") or whose working turn ended ("Ready
   to review."); the title is the run's title (or "A code run") and nothing
   else of the run; a tap opens it (`subrosa://code/<run>`). There is no
   push service: a locked iPhone is told only when iOS grants the app a
   background refresh (`ios_background`, at its discretion, often tens of
   minutes, never after the app was swiped away), or when the person opens
   it. The thirty minutes of P6 are a property of the desk's waits (45
   minutes for an approval or an intent), not a promise that the phone
   rings.
7. **The voice.** Dictation is the app's (`mobile_dictation_*`, the
   transcription model of the account); its text fills the field, read by
   the person before "Send with Face ID". The intent is read aloud with the
   voice chosen in Settings (`renderPreferredSpeech`, injected by the shell)
   when the instruction was dictated, or on "Read aloud". No new dependency.

**Measured.** The gate of idea 7 (20 dictated code instructions, street,
café and wind noise mixed here at 5 dB, `_pilot/p6-c63/voice/mesure.md`):
**10 of 20 misunderstood (50 %), every one visible in the read-back**; with
clean audio 5 of 20; with whisper and the repository's file names as a
prompt, 10 of 20. **The gate (under 10 %) is not passed**: the read-back
catches every misunderstanding, and there are five times too many, almost
all on code identifiers said in French (`Header.tsx` heard "raid",
`payments.rs` "PEM", `2.4.0` "4.0"). The measure skips the person's own
reading of the transcript before sending. Cost: $0.095. The round trip of a
spoken turn with the product's drivers
(`account::sync_code_runs_tests::phone::a_spoken_turn_round_trip_through_the_products_drivers`,
30 samples, the in-memory journal service behind a real socket): the
instruction, phone to its hand-over to the run, p50 0.39 s, p95 0.81 s; the
intent, Mac to phone, p50 0.90 s, p95 0.98 s; the confirmation, phone to
the go-ahead, p50 0.09 s, p95 0.14 s; the three legs end to end, the person
instant, p50 1.40 s, p95 1.81 s. The test fails above five seconds at p95
for a leg the person waits on. Not measured: TLS, PostgreSQL, a mobile
network, Face ID, the run's own reply time.

8. **Prose is the Latin script; what runs stays ASCII.** C6.2's third pass
   keeps every summary the phone is shown to printable ASCII (look-alike
   letters, right-to-left words, combining marks). A phone turn and an
   intent are prose the person speaks and reads, in French as often as in
   English: they have their own closed alphabet (`phone::prose_char`:
   printable ASCII, the letters of Latin-1 and Latin Extended-A but the
   dotless i and the kra, the quotation marks and the ellipsis), typography
   (no-break and thin spaces, typographic dashes) written plain before the
   text is sent and bound (`normalize_prose`), every other rule of
   `phone_safe` kept; a file an intent names stays plain relative ASCII. The
   receiver's closed list (`admit_request`) applies the alphabet of the
   row's rule: ASCII for an approval, prose for a phone turn or an intent.
   Prose admits characters the ASCII rules never weighed, so it has two
   rules of its own (security review of the lot): a `/` opens a path unless
   the character before it is an ASCII letter or digit, `.`, `_` or `-` (a
   closed list the other way round: a path behind « », ‘ ’, “ ”, ¿, ¡, … or
   `~` is refused), and nothing credential-shaped once its non-ASCII
   letters are taken out (an accent cut into a token does not hide it).
9. **The desk types four groups to accept a key** (follow-up L2 of C6.2,
   tightened by the security review of the lot): the whole fingerprint is
   shown and must match the phone's exactly, and the card asks for four of
   its eight groups (64 bits), drawn by `crypto.getRandomValues`, typed as
   the phone shows them; "Accept this key" is offered only once all four
   match. One group (16 bits) was within reach of a key made to share it.
   The command (`code_approval_key_accept`) is unchanged and still checks
   the fingerprint the desk showed; the check of the typed groups is the
   window's.

**The lot's mutants.** One campaign of 26 (the mission's cases: a phone
turn unsigned, replayed or altered and still given to the run, an action
before the intent is confirmed, a stop ignored, a `desk_only` call with a
button, a clock in a screen, a notification that says more than the title;
and their neighbours): 23 killed at once. The three that survived (a turn's
record written again, a text no phone may send judged only by the
receiver's closed list, a long sentence taken for a stop) each got a test;
they are replayed, with the security review's mutants (one fingerprint
group, `Math.random`, a path behind a typographic quote, a token cut by an
accent, any letter admitted as prose), in `_pilot/p6-c63/mutants2.json`.

## Addendum 2026-11-18: the audit of C6.3 (pass 2)

An independent audit (6.5/10) found that the signed path held and that the
hold, the stop and what the screen promised did not. The addendum above is
corrected as follows; where it says otherwise, this one stands.

- **The phone confirms exactly what it showed** (É1). An intent is its
  `Intent:` line and its `Files:` list, and nothing else: a reply with any
  other line (a sentence after the list, a second intent, an order, code)
  is not cut down to its two lines any more, it is published `desk_only`,
  which nothing on the phone can confirm (the phone may stop the turn, or
  send a new instruction). The confirmation hands the run back the summary
  this desk published and the phone signed, word for word ("Proceed with
  exactly this, and nothing else: Intent: … Files: …"), kept in the hold
  in memory, never re-read from a row; never "what you stated".
- **A stop ends a hold only once the turn is interrupted, and only its
  own** (É2). The phone writes `stop <id>`, the id of the newest
  instruction it sent the run; the desk sends `session.interrupt` to the
  run's live session and lifts the hold of that instruction only once the
  runtime acknowledged it (`stop_and_settle`). Not acknowledged (no
  gateway, no session), the hold stands and the turn's outcome says
  `not_stopped`. A stop signed before an instruction never ends that
  instruction's hold. Silence past 45 minutes asks for the same stop, again
  each minute until acknowledged.
- **The hold begins at the hand-over** (M1). An accepted instruction holds
  its run only when it is handed to a live session; with none (the run not
  open in this process, after a restart), nothing is held. The side that
  takes the turn (the window, or the desk's process after three seconds)
  says how it went (`code_phone_turn_report`, desktop only); a failed
  hand-over lifts the hold it began. The phone refuses to send to a run of
  another engine (`code_phone_engine_unsupported`): only Hermes runs take a
  turn from the phone. **What became of a turn travels back**: the desk
  writes an outcome row (rule `phone_outcome`, answered, its summary one
  word of a closed list: `delivered`, `not_delivered:no_session`,
  `not_delivered:failed`, `stopped`, `not_stopped`), admitted only so; the
  phone shows it under each turn it sent, never "sent" alone.
- **The screen says only what the code does** (M2, M3). Dictation is
  marked "Experimental", with the sentence that it mishears file names; the
  parity matrix says the voice is an experiment, with the 50 % and 25 %
  measured, and its test holds it. The intent's files are "files it says it
  will change", and the card says nothing limits it to them; the composer
  says commands it already started keep running and that 45 minutes of
  silence stop its turn. "Correct" became "Refuse and correct"; "Face ID"
  is written only where the key asks for it (iOS).
- **The Mac hides the groups to type** (M4). A key not accepted yet shows
  its fingerprint with the four groups drawn for it blanked where they
  stand; they can be read only on the phone. Drawn once per key by
  `crypto.getRandomValues` (eight 32-bit draws, the four lowest kept).
- **The closed list is sealed, and shells are pinned** (M5). A closed
  module re-exports nothing and imports only types, JSON, closed packages
  and other closed modules, transitively (`account-sync-events` left the
  list: the readers listen to `subrosa://sync-updated` themselves); a name
  a reader imports from a shared wrapper must be declared there, clock-free
  and built on nothing from outside the list; a reader that loops (`while`,
  `do`, a counted `for`) is a reader that polls. A shell's mount must be the
  exact statement the list writes, and every `key` of the shell one of its
  exact list, so neither a clock-keyed ancestor nor a mount that blinks on a
  clock passes. The residue, said: a shell whose clock navigates (pushes a
  route) would remount the screen; that is navigation, and reviewed.
- **The interruption is tested** (M6): a stop performed by the desk goes
  through a gateway seam that a test can stand in for, and the test sees
  `session.interrupt` sent to the run's live session.
- **The pass's mutants and the auditor's trials.** One campaign of 21 (É1:
  a reply cut to its two lines, a go-ahead without the summary or with
  another; É2: a stop that ends any hold, lifts before the acknowledgement,
  lifts on acceptance, names no instruction, is asked once only; M1: a hold
  before any session, a failed hand-over that keeps it, a run of another
  engine, a refusal the phone is not told; M6: no `session.interrupt`, no
  gateway; M4: the whole fingerprint shown, no group blanked, one group
  enough; M5: the auditor's three forms, the re-exported wait and the loop
  apart): 21 killed. The auditor's trials, adapted to the new API only, now
  fail to reproduce E1, E2, E3 and E5; E4 (a `desk_only` intent has no exit
  at the desk) and E6 (the alphabet's probes) are unchanged and recorded in
  `_pilot/suivis.md`.

## Addendum 2026-11-18: the counter-check of C6.3 pass 2 (pass 3)

The counter-check (8.5/10) left three medium findings; they are closed as
follows.

- **A stop is asked a bounded number of times, and each turn has one
  outcome row.** The outcome of a turn is one row whose id derives from the
  turn (UUIDv5), updated in place; the same outcome again writes and wakes
  nothing. A stop no runtime acknowledges is asked at most five times
  (`MAX_STOP_ATTEMPTS`), once a minute; a stop every gateway answers
  without the session (the runtime lost it) strands the hold at once. A
  stranded hold is never asked again; the turn reads "not stopped, the
  session is gone" once; the hold stays, its tools refused. A status
  change never lifts a hold nobody confirmed (security review of the pass:
  a run interrupted and resumed in this process would otherwise act on an
  unconfirmed instruction); a run that is not running is only not asked to
  stop. The hold lasts as long as the desk's process, which ends every
  runtime and session of the run with it; a run resumed after a restart
  holds the phone's instruction in its history only, unheld (recorded in
  `_pilot/suivis.md`). What an
  acknowledged `session.interrupt` does not cover, said: the runtime stops
  at its next checkpoint, so a tool call already in flight when the stop
  is acknowledged completes.
- **An outcome is read only from the run's own device.** The phone shows an
  outcome only when its row names the device its mirror of the run names;
  a row of any other device (a peer of the vault) is ignored. The residue,
  exactly: the mirror is itself a sealed row any holder of the vault key
  can write (ADR-0130 section 3, the class of the mirror), so a peer that
  forges the run's mirror under another device id can also forge its
  outcomes. Nothing acts on an outcome (it is shown, never obeyed); closing
  this would take a desk key that signs mirrors and outcomes, the same open
  question as the mirror's.
- **The anti-polling guard is proven by behaviour, and its patterns grow.**
  Every screen that reads (the runs, a run, the keys, each view of
  `CodeRoute`, the Mac's key card) and the shell that mounts the key card
  (`AccountSettingsSection`) are rendered under a simulated clock: one read
  of each kind on mount, none in thirty minutes without a synchronisation
  event, exactly one more of each when one comes. The patterns stay as a
  net and catch the counter-check's four forms: `AbortSignal.timeout` and
  `queueMicrotask` count as clocks, a reader that calls itself polls, and
  `MobileApp` must render the screen in exactly the frame the list writes
  (`{screen}` once, inside the keyed screen frame), so neither an ancestor
  keyed with an allowed name nor a render that blinks passes. The residue:
  `MobileApp` itself is not rendered by a test (its bootstrap is the whole
  app); it is held by the pinned statement, the pinned frame and the exact
  keys.

**The phone shows the mark (after C6.3's merge, 2026-11-19).** The run's
screen and each approval card say "Without a sandbox: the agent has the
service's rights on this machine." on an explicit `false` only, say that
the device did not say on an absent or null mark (never that the run is
sandboxed), and say nothing on `true`. A card reads the mirror of the run
its request names (`sandboxState`, never `rule-approval.ts`'s
`!== false`). Tested on both surfaces for the three values under the
simulated clock, with no read without the sync event; four mutants
(absent read as jailed, the card reading another mark, the card without
its note, the `!== false` idiom) killed. A run of the app's Code mode sets
its mark from what the app knows when it launches its runtime, never by
default: `true` only when the command it spawned is `sandbox-exec -f` with
a profile that is there (`code_runtime::launch_mark`), `false` when the
run works in the shared runtime and that runtime is known unrestricted (no
jail engages on the machine, or Full mode: `mode_runtime_mark`), and
nothing (unknown) for anything else, a failed write included.

## Addendum 2026-12-01: before the release 1.98.0 (L82, L114, L80, L101, L132)

- **The filters' look-alikes are derived, not listed (L82).** The promise
  "any look-alike slash" had a hand list of nine characters; U+2571 (box
  drawing) and U+1735 (Philippine mark) were missing. A separator is now
  any character whose Unicode confusable prototype (UTS #39,
  `unicode-security`, already a dependency) is exactly `/` or `\`, and a
  test walks the whole code space against the table. (The compatibility
  form, NFKC, was tried as a second source: over the whole code space it
  adds no character the table does not already hold, and a mutant that
  dropped it survived, so it is not there.) `c/o` (U+2105), `%` and the per mille sign are not slashes: their
  reading holds one, they are not one.
- **A title is prose, not a path.** `Fix CI/CD pipeline` was emptied for
  its slash. A project, a model and a name keep the strict rule (a folder's
  name never holds a separator). A title is judged word by word: a path is
  a word with a backslash, two separators or more, a leading or trailing
  one, a dotted segment, a drive or a scheme, a root folder's name before
  a single separator (`Users/morgan`), a file name after it (`src/main.rs`),
  a home (`~`, `~/x`, `~user`; not `~5`), or a home variable. A single
  separator between two plain words is prose.
- **The names of a credential, in the six languages.** `SECRET_NAMES`
  (password, mot de passe, Passwort, Kennwort, parola d'ordine, contrasena,
  senha, the private and secret keys...), read accent-folded at the start of
  a word. A field that is not a title carries none at all. A title may
  talk about one (`Reset password flow`) and may not give one: a `:`, `=` or
  a quote after it, an "is" word then a word (`mon mot de passe est ...`,
  an accented `e` standing alone being Italian's and Portuguese's), or a
  word holding a digit or a symbol. Decision: `password hunter` (an
  alphabetic word, no mark) is read as prose; the window is the title's
  first line and a person chose to write it.
- **A refused turn is said to the phone (L114, L147).** The desk wrote no
  outcome for a turn it refused, so the phone read "Waiting for your Mac."
  for ever. A refusal of a turn now publishes one of four words of
  `OUTCOMES`, admitted by the receiver's closed list like the others:
  `not_accepted:key` (the key was never accepted on this Mac, or is
  unknown or another device's), `:expired`, `:clock` (an expiry the desk
  cannot believe) and `:invalid` (anything the desk could not check). The
  phone tells why and what to do (`turnState`, six languages). The same
  turn decided twice, and another desk's run, say nothing; a new turn that
  reuses a served turn's nonce is never served and is told `:invalid`; and
  a turn that already has an outcome never loses it.
- **A phone whose clock is wrong does not sign (L101).** The desk set aside
  without a word what a phone dated more than ten minutes ahead. The
  account service's `Date` is the witness a device has; the offset of its
  last answer is kept (`approvals::clock`), and a device off by more than
  five minutes (half what the desk tolerates) refuses to sign a turn or a
  decision and says so. A device that never heard the service is not
  refused.
- **The apps that hold mirrors back are named (L80).** `blockers_json`
  holds `{"format": [...], "mirrors": [...]}` (the older array is still
  read as the format's list), and the account storage card says which
  devices the runs wait for.
- **The revoke confirmation takes the keyboard (L132)** from
  `useModalFocus`: focus on "Keep it", Tab stays, Escape keeps the key,
  focus returns to the button that asked.

## Addendum 2026-12-03: approval rows keep no retention yet (L104)

`code_approval_requests`, `code_approval_decisions` and `code_approval_verdicts`
have no age limit. This is a decision, not an oversight, and no sweep is added
for the first release:

- **They are small and bounded by the person's own use.** A row is about half
  a kilobyte, a request leaves three of them (request, decision, verdict), and
  an approval is a person's click: a hundred a day is about 55 MB a year of
  the account's 5 GiB, far below what the runs' mirrors and the files weigh.
- **A sweep touches what protects the person.** The verdict of a decision and
  its nonce are what keeps a decision from being applied twice ("a nonce that
  served once never serves again"). Deleting them is safe only once the
  decision's own `expires_at` has passed by a margin every device's clock
  respects, and the request and decision rows are synchronised, so a deletion
  is a tombstone that must reach the phone before the phone is allowed to
  send the same decision again. That is a change to the replay rule and to the
  synchronisation together, to be made with its own audit, not squeezed in
  before a release.
- **What would end the question.** A measure of the rows' weight in the quota
  (the account storage card already counts them) above a share of the quota
  chosen then. Until it is read, the rows stay; a person who wants them gone
  removes the run's mirror, which does not touch the verdicts.

The order of a future sweep is fixed here so it is not re-decided: requests
and decisions closed for more than 30 days and past their expiry by a day,
deleted with their tombstones; verdicts and nonces last, after both are gone
from every device that holds them.
