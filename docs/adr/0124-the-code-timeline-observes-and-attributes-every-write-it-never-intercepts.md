# ADR-0124: The code timeline observes and attributes every write, it never intercepts

Date: 2026-10-24. Status: accepted. Builds on
[ADR-0090](0090-office-files-are-written-by-the-app-and-code-mode-reviews-from-a-recorded-start.md)
(Code mode and its change review, addendum of the same date),
[ADR-0123](0123-code-events-are-one-neutral-contract-with-two-adapters.md)
(the `CodeEvent` contract and the headless CLI),
[ADR-0014](0014-per-session-working-folder.md) (the working folder grant) and
[ADR-0018](0018-ios-background-work-is-durable-rows.md) (durable rows before
live work). Lots C1.1 and C1.2 of the Code plan. Migrations 082 and 083.

## Context

The first tier of the Code plan has one gate that the person can feel: every
step of a run can be undone, the files a shell created included. The engines
write the folder themselves. Hermes' `patch`, `write_file`, `terminal` and
`execute_code` open files directly; an `npm install`, a code generator or a
`terminal(background=true)` process write after their call has returned; a
delegated subagent writes from another session; later, Claude Code and
opencode will write from processes the app does not own at all. Meanwhile the
person may edit the same folder in their own editor.

Three shapes were possible. The client could be the master of writes (the
engine asks the app to write, ACP's `fs` capability): that holds for no
engine Sub Rosa runs, since Hermes ignores it and a shell never asks. The
runtime could be patched to report each write: the managed patch list
(`cron-shadow,ws-origin,service-label`) is a cost paid at every runtime bump,
and it would still miss a shell. Or the folder could be observed: snapshot it
around each call, and attribute what changed.

The pinned runtime (docs/hermes-code-surface.md) settles the details. Its own
checkpoints (`tools/checkpoint_manager.py`) snapshot once per turn and only
before edits and commands that look destructive. Its `pre_tool_call` hook runs
for a whole parallel batch before any call of it executes, so a snapshot
there cannot separate two edits of one batch; its `tool_execution`
middleware wraps each execution, agent-loop tools included, so it can.

## Decision

1. **Observe, never intercept.** No engine's write goes through the app.
   Around each tool call that may change the folder, the runtime's
   `subrosa_code` plugin (`src-tauri/src/hermes/subrosa_code.py`, installed
   and enabled like `subrosa_guard`) tells the app the call begins and ends,
   from the `tool_execution` middleware. No managed patch is added.
2. **One snapshot per edge, in a shadow git store.** The app keeps one git
   directory per working folder under its data folder
   (`<data>/code-timeline/<hash>/`, never in the folder), run with `GIT_DIR`
   on it and `GIT_WORK_TREE` on the folder. A snapshot is `add -A` then
   `write-tree` on the store's own index: one tree object, no commit. When
   the folder is in a repository, the store borrows its objects through
   `objects/info/alternates` and starts from a copy of its index, so a
   snapshot rehashes only what changed and the person's repository receives
   no object, no ref and no index write. Git runs without the person's global
   or system configuration (no hook, no clean filter, no fsmonitor of
   theirs), with `index.version 4` and the untracked cache. What the
   repository ignores stays out (its rules as they apply in the folder,
   parent folders' included), and so does any untracked file over 10 MiB.
   Each step's tree is pinned under `refs/subrosa/runs/<run>/<n>`; a daily
   `gc --prune=7.days` drops what nothing pins, and over 2 GiB a store drops
   its oldest run's steps.
3. **A step is what changed between two snapshots, attributed.** At a
   call's beginning the folder is snapshotted, so what changed before it is
   not counted as its own; at its end, what changed since the last snapshot
   is the call's step. When calls overlap, a file goes to the call whose
   arguments name it, else to the calls the watcher saw open when the write
   arrived. What changed while no call was open is a step too, attributed by
   a `notify` watcher (FSEvents on macOS) at the moment it saw the write: to
   a background process an earlier call left running while that process is
   alive (its pid comes from the call's result; its call when there is one
   such process), otherwise to the person, by hand. Without a watcher report
   the same rule is applied at snapshot time.
4. **A rewind restores files, and never the person's.** Returning to step
   `n` first records what changed since the last step, then puts back, file
   by file, what step `n`'s tree has: rewritten, mode included, or removed
   when the step did not have it (the folders the removal emptied go too).
   A file changed by hand after step `n` is left as it is and reported. The
   rewind is a step of its own (`rewind`, with the step it returned to), so it
   can be undone in turn. Ignored files are outside the timeline: a rewind
   never deletes a `node_modules` it never recorded.
5. **The app observes; the runtime only reports.** The plugin talks to the
   **code service** (`src-tauri/src/code/service/`): HTTP on `127.0.0.1`, a
   free port, a random bearer token, both passed in the runtime's
   environment (`SUBROSA_CODE_URL`, `SUBROSA_CODE_TOKEN`) where every other
   runtime variable is set. One service per process, started with the first
   runtime by the app and by the CLI; later lots add routes to it. Its routes
   only record (`POST /step/begin`, `POST /step/end`); none restores, reads or
   deletes a file. A rewind is a desktop command (`code_timeline_restore`) or
   a CLI subcommand (`subrosa-code rewind`), never a request from the runtime.
   A request without the token, or carrying a browser's `Origin`, is refused.
6. **The timeline fails open.** A service that does not answer never blocks
   a tool: the plugin logs it and the call runs untracked. The opposite
   choice would let a crashed app freeze every chat.
7. **One record.** Hermes' checkpoints stay off, explicitly
   (`checkpoints.enabled: false` in the rendered config), so a step has one
   source of truth.
8. **Durable rows.** A run is a `code_runs` row (folder, session, engine,
   mode, model, budget, status, source) and each step a `code_run_steps` row
   (number, call, tool, tree, files, cost, attribution), written as steps are
   recorded. A rewind works from the rows, in a later process.
9. **The plugin also recomputes the replacement strategy.** Hermes'
   `fuzzy_find_and_replace` is pure, so the plugin runs it on the file before
   a `patch` and sends the strategy with the beginning; it reaches the
   `tool.completed` event's `edit.strategy` and the step's row.
10. **Code mode's start is step 0.** The change review (ADR-0090) compares the
    folder with the run's first tree instead of a copy of its files, so the
    20,000-file limit goes (ADR-0090 addendum).

## Consequences

- Every write is seen whoever made it: a shell's output, a background
  process's log, a subagent's edit (its session's lineage leads to the run),
  and later an external engine's, since the watcher and the snapshots do not
  depend on the engine telling the truth.
- Attribution is about time, not about processes. A write the person makes in
  their editor while a call is open is attributed to that call, and a write
  made while a background process lives is attributed to that process. The
  second is the cautious error for the timeline (it stays reversible) and the
  wrong one for the person's protection; it is said here rather than hidden.
  FSEvents names no writer process, so nothing better is available without
  interception.
- Two edits of one parallel batch are separated by their arguments; a shell
  running in parallel with an edit shares the edit's window, and its output
  lands in one of the two steps, never in none.
- Each modifying call costs two snapshots. With the stat cache and the
  untracked cache, that is milliseconds on a modest repository; the first
  snapshot of a folder outside git hashes everything once, when the run
  starts.
- A token in the runtime's environment is readable by the agent's own shell
  commands. It lets them forge observations, not restores; a forged end
  can only mis-attribute.
- The store grows with what the runs write (unpinned objects go after seven
  days; the ceiling bounds the rest). Showing its size in Settings is left
  to the Settings work of P2.
- The service and the timeline are desktop-only: the phone runs no code run.

## Alternatives rejected

- **The client as master of writes (ACP `fs`, a write proxy).** No engine
  routes its shell through it; it would see edits and miss everything that
  makes a rewind worth having.
- **A managed Hermes patch reporting writes.** One more patch to re-apply at
  every runtime bump, blind to subprocesses, and of no use for an external
  engine.
- **Hermes' own checkpoints.** One per turn, only before destructive-looking
  commands, and a second source of truth.
- **Snapshots at `pre_tool_call`.** A parallel batch runs all its hooks before
  any call executes, and a background process or a delegated child writes
  after its call returns: the snapshot does not bound the step.
- **Commits in the person's repository, or a temporary index in it.** ADR-0090
  already refused writing objects into it and running its clean filters; the
  shadow store reads its objects and writes its own.
- **Failing closed when the service is down.** Safer for the timeline,
  unacceptable for the chat: a tool should never wait on the app's
  bookkeeping.

## Addendum 2026-10-24: what two independent audits found, and the rules since

Two audits of the first implementation found nineteen defects, a security
review four more. The decisions above stand; these rules sharpen them
(this addendum was revised before the branch merged, after the second
audit).

1. **A rewind keeps every change it is not sure of.** Decision 3's own
   consequence (a write the person makes while a background process lives is
   attributed to the process) made decision 4 false in practice. A rewind
   now undoes only what a tool call certainly changed. A file given to a
   call is *uncertain* when the call names the files it writes (`patch`,
   `write_file`) and did not name it; when it went to one of several
   parallel calls by a guess; when a background process was alive at the
   time; or when the call did not name it and lasted more than 30 seconds.
   Every background step is uncertain, and so is everything an end reports
   for a call whose beginning never reached the app. Uncertain files are
   recorded per step (`code_run_steps.uncertain`, in migration 083, which no
   release has applied) and kept by a rewind like the person's own
   (`keptUncertain`) unless it is asked to include them
   (`includeUncertain`, `--include-uncertain`), which the change review
   will offer only after the person confirms. What this does not promise:
   a file the person edits during a call shorter than 30 seconds that does
   not name its files (a quick shell command) is still the call's, and a
   rewind undoes it. FSEvents names no writer, and nothing better is
   available without intercepting.
2. **The person's last version, not the current one.** A file changed by
   hand and changed again by a call afterwards goes back to the version the
   person left.
3. **A rewind acts on a link, never through it, and never while a
   background process lives.** A restore confines the folders on the way
   (none may be a link) and acts on the entry itself; after each write or
   removal it checks again that the folder it wrote in still resolves
   inside the working folder, and stops (`stopped`) if not. A rewind, and a
   revert of the change review, is refused while a background process of
   the run is alive (`code_timeline_background_alive`): such a process could
   swap a folder for a link between the check and the write. The legacy
   review's revert uses the same confinement.
4. **No call holds the timeline.** The plugin always sends a call's end
   once it sent its beginning, and the end of every turn it sees
   (`POST /turn/end`, from `post_llm_call`, which the runtime sends only for
   a turn that completed with an answer); the app also ends a turn's open
   calls when the gateway tells the window that the turn ended, failed or
   was interrupted, and the CLI at the end of each invocation. A call still
   open when its runtime process is gone (each beginning names its pid), or
   after an hour, ends then. At most 64 calls are open per run, and a
   beginning that arrives after its own end opens nothing.
5. **One process per folder, and one rewind against no open call.** A
   process that follows a folder (a live run of the app or of the CLI)
   holds that folder's lock (`<store>/live.lock`, `File::try_lock`) from
   before step 0 is snapshotted until the run closes; another process's
   rewind, live run or prune of that store is refused meanwhile, and a
   start that fails leaves its row `failed`, never `running`. A lock just
   released can read as held for an instant while this process spawns a
   child (the child carries the descriptor from its fork to its `exec`;
   measured on macOS, about 7 % of re-acquisitions under four spawning
   threads), so taking the lock waits out two seconds before calling it
   held. Inside one process, a rewind is refused while another run on the
   same folder has a call open, and maintenance never unpins a run being
   rewound. A step written under a number another process used fails
   instead of being swallowed.
6. **The app follows a chat's run from its next message in Code mode** and
   lets it go only once a turn has ended and the runtime has said nothing
   for ten minutes (no beginning, end or turn end); a stale call is ended by
   that check. An open chat costs no watcher and holds no lock.
7. **Git on the person's repository runs nothing it configures.** Every
   command aimed at it (`code::repo_git`: the shadow store's few reads, the
   legacy review, the council's evidence) overrides each setting that starts
   a program (`core.fsmonitor`, hooks, every filter driver the
   configuration defines, `core.sshCommand`, transports) in the command's
   own scope, through `GIT_CONFIG_COUNT` and its numbered key and value
   variables: a driver is named by the repository, and `-c` would read a
   name with `=` in it as another key. A file routed to a filter driver is
   not put back by the legacy review.
8. **The person's global ignore file applies** to the store, read once.
9. **One ceiling over the stores that may be pruned.** A maintenance pass
   runs when a run starts and ends, in the app and in the CLI alike; while
   the stores it may prune weigh more than 2 GiB together it drops the
   oldest run's steps wherever they are, never a run a process follows or
   is rewinding, and stops when nothing is left to drop. A store another
   process follows is neither pruned nor counted. The app's
   `code_timeline_store_size` command says what the stores weigh.
10. **Borrowed content is copied in.** The repository's objects are lent per
    command (`GIT_ALTERNATE_OBJECT_DIRECTORIES`), so the store can tell what
    it holds itself; at step 0 and at every step, a blob of a changed file
    the store only borrows is copied into a kept pack of its own. A file
    whose content is gone anyway is reported (`gone`).
11. **The token never travels in an environment.** For each agent runtime
    it spawns (`hermes dashboard`, the process that runs tools), the app
    writes a file of its own, owner only, under the runtime's home: the
    address and a token issued for that spawn. The environment carries only
    the file's path; the plugin reads the file when the runtime loads it,
    before any tool runs, deletes it and keeps the token in memory, so
    neither a command of the agent nor a `ps eww` of the runtime sees it.
    Hermes loads plugins lazily, in whichever of its processes needs them,
    so a helper spawn gets no file, and a file still there when the next
    runtime of the same home is spawned is deleted and its token revoked.
    What stays true: until the runtime builds its first agent, the file
    sits in its home, which the agent cannot run in yet; a `hermes`
    subcommand the dashboard itself spawns before that would inherit the
    path and could take the file first, and the calls would then run
    untracked.
12. **Every tool is framed but the ones that cannot write**, an explicit
    list verified in the pinned runtime's source (`read_file`,
    `search_files`, `session_search`, `clarify`, `todo`, `memory`,
    `skills_list`, `skill_view`, `read_terminal`, `web_search`,
    `web_extract`, `vision_analyze`, `video_analyze`) plus `delegate_task`,
    whose children run in the same process through the same middleware and
    have their own calls framed. An MCP tool, or a tool a runtime update
    adds, is framed. A beginning waits up to 30 seconds (the turn waits on
    the tool anyway), and beginnings that waited on one snapshot share it.
    Measured on this machine: a write call costs about 100 ms (p50, p95
    105 ms) on a repository of 2,000 files and about 155 ms (p95 166 ms) on
    this repository's own working tree (3,871 tracked files, its ignored
    `node_modules` beside them); a beginning alone 33 and 59 ms; an
    unframed call nothing.
13. **The recomputed strategy is the runtime's**, read the way the runtime
    reads and, for a V4A patch, validated and applied in its order. A test
    compares the two on a corpus, against the installed pinned runtime when
    there is one and always against the files of the pinned source vendored
    in `src-tauri/tests/fixtures/hermes-pinned/` (MIT, commit 3ef6bbd2,
    sha256 of each file checked against the installed runtime), so it runs
    in CI.
14. **Windows.** A process is alive while its handle's exit code is
    `STILL_ACTIVE`; a background process whose pid is unknown counts as
    alive for thirty minutes, not for the rest of the run.
