# ADR-0142: An editor's session is a process of its own

Date: 2026-11-22. Status: accepted. Builds on
[ADR-0123](0123-code-events-are-one-neutral-contract-with-two-adapters.md)
(Hermes through its gateway, ACP for the engines), [ADR-0126](0126-code-rules-judge-each-command-and-ask-what-they-cannot-read.md)
(the code rules and project trust), [ADR-0127](0127-a-run-reaches-the-network-only-through-its-own-proxy.md)
(a run's network), [ADR-0128](0128-an-external-engine-reaches-carpe-diem-through-a-metered-passthrough.md)
(the ACP client) and [ADR-0140](0140-the-jail-writes-nothing-read-outside-it.md)
(the jail). Lot C8.7 of the Code plan (idea 13). No migration.

## Context

Idea 13 turns the direction of ACP around: Sub Rosa becomes the agent an
editor starts (Zed's `agent_servers`, a JetBrains IDE's ACP agents), so a
person who stays in their editor gets Carpe Diem's inference in a TEE, Sub
Rosa's soul, rules and jail without opening the app.

The pinned runtime already has an ACP server (`hermes acp`,
docs/hermes-code-surface.md, section 8), and it is not fit to serve two
sessions: `prompt` runs every session's agent on one thread pool and sets the
process-wide `os.environ["HERMES_SESSION_ID"]` around each run, so two
concurrent prompts overwrite each other's value. It also refuses an approval
in silence after 60 seconds, hard-coded, and it loses `clarify`, sudo and
secret prompts, subagent events, `compress` and `branch` compared with the
gateway.

Three ways were open:

- **Speak ACP from Rust over the gateway**: one runtime, the gateway's
  methods mapped to ACP. Every session would still share one runtime's
  process, its home and its environment, and the mapping would be a second
  adapter to keep against every runtime bump.
- **Patch the runtime's ACP server** (a context variable for the session id,
  a configurable timeout). A new managed patch, re-applied at every pin, on a
  module that changes between pins (`acp_adapter` changed in all but two
  files between 0.17 and 0.19).
- **One process per session**, the runtime's ACP server unpatched in each.

## Decision

1. **`subrosa-code acp` is a facade; each `session/new` starts a process of
   its own.** The facade (`code::cli::acp_engine::facade`) speaks ACP to the
   editor on stdio and starts `subrosa-code __acp-session` per session. That
   process builds what `subrosa-code run` builds (the backend on the `/v1`
   rail, the run's completion proxy, its egress proxy, the code service with
   the rules and the run's guards, Sub Rosa's soul and plugins) around
   `hermes acp` under the jail, on pipes, in a home of its own
   (`<data>/code-cli/hermes-acp-<id>`, beside the CLI's so the person's
   rules, trust answers and checks are the CLI's own) with a jail temp
   folder no other session reads or writes (`$TMPDIR/sr-jacp/<id>`). No two
   sessions share a runtime, an environment, a home or a temp folder; no
   Hermes patch is added. The session process refuses a second
   `session/new`, so a facade that tried would fail, not mix.
2. **Lines never cross sessions.** A line of a session's process reaches
   the editor only when it speaks for that process's own runtime session; a
   line that names another session is dropped, and a permission request
   that does is refused without asking. The facade numbers what it asks the
   editor itself and answers the runtime by its own record.
3. **The folder is the one `session/new` names, and its trust is read, never
   given.** The folder is validated as any working folder; its trust comes
   from the CLI's own answers (`<data>/code-cli/code-project-trust.json`),
   read by the facade and again by the session's process. A folder not
   trusted is read-only (no write grant to the jail, plan mode for the
   rules), and the editor is told so in a sentence. **A project approval is
   never given through ACP**: no method, option or `_meta` the editor sends
   writes one, and the session's runtime is started with `trust_folder`
   off. The person approves a folder in Sub Rosa or with
   `subrosa-code trust <folder> --fingerprint <shown>`, which answers for
   exactly the content it showed. Without the sandbox (Windows, or Seatbelt
   missing) nothing can hold a folder read-only, so a folder not trusted
   does not open there; a trusted one opens with the label "No sandbox"
   sent to the editor, and the rules ask what only the jail would have
   bounded (builds and tests ask without it).
4. **Approvals.** The runtime's "ask" (an edit, a command the code rules
   ask about, a check) reaches the editor as `session/request_permission`,
   with two options only, "once" and "no" (the app keeps "this session" and
   "always", ADR-0126); any other answer is a refusal, and so is a late one.
   The adapter's 60 s timeout is not configurable, so the facade answers
   first: with no answer within 45 s it refuses, out loud, and the editor
   reads why. **A card is never read from the runtime's text**, which a
   model or a file it read can fill with the plugin's code and a forged
   card: the session's process asks the code service, which runs in it,
   for the card it issued (by the id the plugin's description names, for
   this session, taken once, and only from a description that starts with
   the plugin's code and is the card's JSON to its end), and attaches it in
   `_meta.subrosa`, which it removes from anything the runtime wrote. The
   editor reads that card's sentence and its whole command first, every
   control, bidirectional or zero-width character escaped, beside the
   runtime's request left as it came (its `rawInput` untouched, its text
   escaped). A command longer than 2000 characters, or one a card shows
   only in part, is refused with its length, never cut.
5. **Auto mode is off in ACP.** The only mode offered is "ask before
   edits"; `session/set_mode` to anything else, `session/set_config_option`
   and `session/set_model` are refused, a mode update from the runtime to
   another mode is not relayed, and `initialize` says `autoMode: off`. When
   C8.1's labels of untrusted text merge, the place where an approval is
   matched to its request (`facade::editor_answer`) is where a label must be
   checked: in ACP only the person's own answer approves, never text.
6. **What is lost is said.** `initialize` lists, in the person's language,
   what the runtime's ACP server does not carry (`clarify`, sudo, secrets,
   subagent events, `compress`, `branch`, background wake-up) and what the
   engine does not offer (loading, resuming, listing or forking a session;
   the editor's MCP servers, which are not started). The session's budget
   is the one `acp --budget` gives each session.

## Consequences

- A session costs a backend and a runtime of its own (about 8 s to open on
  the bench Mac); an editor that opens many sessions pays that each time.
- The facade has no state of its own to lose: a session's process that dies
  is said to the editor, its turn answered with an error, and the others go
  on. Its watch stops what its jail left and its backend if it dies; the
  facade closing its input stops it in order.
- A session ends with its editor tab; nothing of its home is kept (a debug
  build keeps it when `SUBROSA_ACP_KEEP_SESSION` is set).
- The C8.7 walk found that the code service handed its coordinates only to a
  runtime started as `dashboard`: an `acp` runtime's plugin ran every call
  untracked. `RUNTIME_COMMANDS` is now the closed list (`dashboard`, `acp`),
  tested on the session's own command line. The plugin still fails open when
  it gets none; a proof that it is armed before the first prompt is a
  follow-up.
- The provenance journal (C8.2) is not merged: when it is, a session's
  process is where its records start (`session::open_and_relay`, at the
  registration of the runtime's session).

## Addendum 2026-11-22: after the independent audit (7.0/10)

The audit played the real `subrosa-code acp` against the real runtime and
jail with a played model (`_pilot/audit-c87/`). What changes:

- **The runtime's slash commands are a closed list.** Only `/help`,
  `/tools`, `/context` and `/version` reach the editor in the runtime's
  `available_commands_update`; a prompt that is another of the runtime's
  commands (`/model` changed the session's model, `/reset`, `/compact`,
  `/steer`, `/queue`, or any it announces) is refused with a sentence.
  `/compact` stays off, so `compress` stays in `lost`.
- **An approval given in the app counts.** The CLI reads its own answers
  and the app's (`<data>/code-project-trust.json`), the latest answer
  winning, a tie keeping the folder read only; the fingerprint still has to
  match. Both files sit in the data folder the jail closes to reads and
  writes, proved under the real Seatbelt. The sentences that say "in Sub
  Rosa" are now true.
- **What a person cannot see is escaped** in the card, the title and the
  text: every Cc, Cf, Zl and Zp character and every default-ignorable code
  point (Unicode 15.1).
- **A stop always ends as `cancelled`.** Hermes 0.19's ACP server answers
  an error to a prompt stopped during a tool or an approval and then queues
  every later prompt without running it (`is_running` stays set). No patch:
  the facade answers the editor `cancelled`, refuses the approval the
  stopped turn waited on, and when the runtime answered an error, or did not
  end the turn within 10 s, it gives the session a new process on the same
  folder with the same trust, says so, and runs a prompt sent meanwhile
  there; past three, the session is declared ended.
- **A session's sweep takes its own run's orphans alone.** A session's
  process and its watch know no other session's runs (another process holds
  them), so their sweeps no longer take an orphan of the jail that is not
  their run's; the app's own stops keep their rule.
- **Stopping a session's process never holds the others** (a thread of its
  own), and a session that died leaves nothing for long: each session's
  process holds a lock for its life, and the facade's start removes what a
  session whose lock no one holds left (home, jail temp folder, profile,
  log, runtime record).
- **A request labelled as the rules' whose card is not found is refused**,
  never relayed as text; a card expires after 120 s.
- **Not on Windows yet.** `subrosa-code acp` refuses to start there: the
  session's process is started and stopped the Unix way, and without the
  jail no egress proxy filters the network (the rules still ask). The
  "No sandbox" path stays for a Mac without Seatbelt, and the note says the
  network is not filtered.

## Addendum 2026-11-22: after the second look (8.5/10)

- **A card is never read as Markdown.** Zed draws a tool call's content as
  Markdown, where an HTML comment or a link could hide part of a command:
  the command the rules ask about, and the runtime's own text, sit in a
  fenced block whose fence is longer than any run of backticks or tildes
  they hold; the title has Markdown's punctuation escaped.
- **Every process of `subrosa-code` takes its own run's orphans alone**
  (`main_with_args`), a `run`, its watch and an editor's session alike: the
  jail's marker is the binary's, so a run's end otherwise took a live
  editor session's daemon (the CLI's sweep, ADR-0140, now scoped as the
  session's).
- **The budget is the editor session's.** Each session's process says what
  it spent (`_subrosa/spent`, every half second and once more as it stops,
  heard by the facade even while it replaces it; the runtime cannot write
  it); a replacement starts with it (`--spent`), so the budget covers every
  process a session gets, give or take a completion in flight.
- **The audit's free essays are kept** (`scripts/acp-engine-essays/`), played
  against the real binary with the played model.
- **A prompt sent while a stopped turn has not ended waits** in the facade
  and runs after it (or on the new process), never only queued by the
  runtime. `/help` is answered by the facade with the commands offered.
- **An answer about a folder dated more than five minutes ahead** is read
  as undated: it never wins, and alone it keeps the folder read only.
- **A session's lock is the one at its path**, checked after it is taken,
  and its log is opened once the lock is held: a facade's sweep never takes
  a starting session.

## Addendum 2026-11-23: the budget's edges, the title (finishing pass)

- **A prompt is checked before it reaches the runtime**, once the
  completion the last turn ended on is counted: its usage is counted as its
  stream closes at the proxy, which can be after the runtime said the turn
  ended. The prompt waits for that, two seconds at most. The budget can still
  be passed by the one completion under way when it is reached.
- **A turn the budget stopped ends as `max_tokens`**, never as the
  runtime's error. Of the frozen schema's reasons, `cancelled` is the
  editor's own stop, `refusal` says the model would not answer, and
  `max_turn_requests` counts model requests. `max_tokens` says that the turn
  ran out of what it could use.
- **The approval prompt's title is inline code**, not escaped punctuation.
  It reads the same rendered as Markdown and shown as plain text, which
  JetBrains IDEs may do.
- **The essays in `scripts/acp-engine-essays/` are not in CI.** They need
  the dev runtime and the macOS jail. They are played by hand at every
  change to the engine and at a lot's closing gate.

## Addendum 2026-11-23: the session's provenance journal (merge with C8.2)

- **An editor session keeps a CLI run's provenance journal** (ADR-0131).
  Its process follows the run from its registration, as before, and closes
  it as `subrosa-code run` does, once its processes are stopped: what is
  queued is written, then a `run_end` checkpoint is signed when its key came
  from the keychain. A session handed the facade's dev key signs nothing
  (ADR-0123).
- **Each approval the runtime asks and the facade relays is journaled** as
  a CLI run journals one: `approval` requested, then resolved (`by: user`
  for the person's answer, `by: policy` for the refusal at the deadline or on
  a stop), then a `permission` line, judge `engine` (`by` null for the
  person, `policy`, or `classifier` when Sub Rosa refused before anyone was
  asked). No new type of line: the format stays version 1.
- **Who answered is the facade's word, never the editor's.** The facade
  marks its answer to the session's process (`_meta.subrosa.by`), and the
  process takes the mark off before the runtime reads it. An answer without
  a mark is read as Sub Rosa's refusal, never as the person's.

## Addendum 2026-11-26: C8.1's labels in an editor session (merge with C8.1)

- **An editor session has no Auto** (`policy::DEFAULT_MODE`,
  `auto_mode_is_off_in_acp`): every call the rules ask about is the
  person's answer in the editor, once or no. No answer of Sub Rosa's ever
  allows (the deadline, a stop and a request it cannot route or show all
  refuse), and an editor never writes a rule ("for this session" and
  "always" are not offered). So no editor answer approves a call without
  the person's own gesture, whatever text the session read.
- **What the session read and does not trust is said on the approval
  itself.** When the run read text the runtime's scanner flagged, or that
  claims an approval (C8.1's taint, `code::auto::state`, fed by the plugin
  in Build too), the session's process marks the request
  (`_meta.subrosa.untrusted`, the findings' words only, a mark the runtime
  cannot write or take off), and the editor is shown a warning on the
  request (after the rules' own summary when there is one,
  `policy::editor_permission`): the request may come from that text,
  approve it only if you asked for it.
- **Where Auto would plug in.** If Auto ever comes to editor sessions, the
  judge answers in the session's process, at `Relay::runtime_line` on a
  `session/request_permission`, before the request is relayed (as the CLI's
  arbiter answers before the person's card), with the run's taint already
  at hand there; the facade's `editor_answer` stays the only way the
  person's answer reaches the runtime.

## Addendum 2026-12-01: the plugin presents itself, or the session does not open (L248)

The C8.7 walk left the plugin failing open: a runtime that was handed no
coordinates loaded `subrosa_code` all the same and ran every call
untracked, with no rule and no step, and the session never checked. It is
closed in two places, both failing closed:

- **No coordinates, no start.** `service::spawn_named` names the spawn
  `apply_env` prepared; a code runtime whose command carries none is not
  started, by `headless::start_runtime` (the CLI and the editor sessions,
  `code_rules_not_armed`) and by the app's Code mode
  (`code_runtime::start`, through `service::refusal_unarmed`). The person
  reads one sentence (`service::unarmed_reason`): the code rules could not
  be set up, nothing would have been checked or recorded, reopen Sub Rosa.
- **A plugin that does not present itself is not a session.** At the end
  of `register`, with coordinates and its rules' gate in place, the plugin
  posts `/plugin/armed` (`{"rules", "timeline"}`) with its spawn's token,
  the only token that can. The service marks the spawn armed only when both
  are true. `session::open_and_relay` waits for it (ten seconds, in slack
  for a loaded machine) before it registers the session and before the
  editor hears of it; without it, `session/new` is answered with the
  reason and the process ends failed. A runtime whose plugin did not load,
  or loaded without hooks, never gets a prompt.

What this does not cover, said plainly: the app's own Code mode chat and
the CLI's `run` check the coordinates at the start but do not wait for the
plugin's presentation (their first `/rules/decide` already asks the person
when the service cannot be reached, and a plugin that never loaded is the
case the ACP session closes). A later lot may wait for it there too.

## Addendum 2026-12-02: a runtime that answers is kept only when its plugin presented itself (L248, read again)

The addendum above left a limit: the app's Code mode and the CLI's `run`
checked the coordinates but did not wait for the plugin. A fresh reading
found that this was a medium defect, not a margin. Hermes catches a plugin
whose import or `register` raises, logs "Failed to load plugin" and goes
on, so a runtime with coordinates and no plugin answers its probe and runs
every tool with no rule and no step (the jail alone remains).

The dashboard discovers its plugins before it serves, so a dashboard that
answers has already heard its plugin present itself, or never will. Both
starts now end there:

- `headless::start_runtime` (the CLI's `run`), after `wait_for_hermes`;
- `code_runtime::ready_and_ruled` (the app's Code mode), which holds the
  readiness probe and the same gate, and ends and forgets the registered
  runtime when either fails.

Both ask `service::require_armed` (ten seconds, `ARMED_WAIT`, shared with
the editor session) and tell the person `unarmed_reason`, never a word of
the runtime's. The three starts of a code runtime are now alike: no
coordinates, no start; no presentation, no session.
