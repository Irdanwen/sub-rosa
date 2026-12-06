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

## Addendum 2026-10-24: what independent audits found, and the rules since

Independent audits of the first implementation, and a security review,
found the defects these rules close. The decisions above stand; these rules
sharpen them (this addendum was revised before the branch merged, after
each audit).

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
3. **Every write the app makes in the folder is confined by descriptors**
   (`code::confined`). The rewind, both versions of the change review's
   revert and the code service's coordinates folder open the root folder,
   then each folder on the way from the one before with `O_DIRECTORY |
   O_NOFOLLOW`, make missing ones with `mkdirat`, write a temporary of a
   random name created with `O_CREAT | O_EXCL | O_NOFOLLOW` and move it with
   `renameat`, and remove with `unlinkat`, all relative to the parent's
   descriptor: a link on the way is refused, never followed, even one
   swapped in while the rewind runs (a test swaps a parent folder for a
   link in a loop during 200 rewinds and finds nothing written outside), and
   a link at the name itself is replaced or removed. With the race closed, a
   background process no longer stops a rewind (an earlier version refused
   it, which blocked every rewind while a dev server ran): what such a
   process wrote is uncertain, the rewind reports `backgroundAlive`, and the
   interface says so (from C2.3; `null` for a rewind of a run no process
   follows, whose processes are not known there). Windows, where the
   runtime has no write jail, checks the path and then writes.
   **Modes:** a rewritten file keeps the mode it has in place (a `.env` at
   0600 stays 0600); a rewind takes only the execute bit from the tree, set
   or cleared from the mode in place; a new file is 0666, or 0777 when the
   tree says executable, less the umask; the legacy revert keeps the mode in
   place. A temporary's name is cut to stay within 255 bytes; it is created
   at its final mode before a byte is written; setuid, setgid and sticky
   bits are never carried over. git records only the execute bit, so a file
   deleted and then restored by a rewind is born again at the default mode
   (0666 or 0777 less the umask), not at the mode it had.
4. **No call holds the timeline.** The plugin always sends a call's end
   once it sent its beginning, and the end of every turn it sees
   (`POST /turn/end`, from `post_llm_call`, which the runtime sends only for
   a turn that completed with an answer); the app also ends a turn's open
   calls when the gateway tells the window that the turn ended, failed or
   was interrupted, and the CLI at the end of each invocation. A delegated
   child's turn end closes the child's calls only: it does not end the
   run's turn. A call still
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
   held. Measured: 1,422 refusals in 20,000 re-acquisitions (7 %) with four
   threads spawning processes, none without; in the unit test's tighter
   loop of 300, 93 (31 %). Inside one process, a rewind is refused while
   another run on the same folder has a call open, and maintenance never
   unpins a run being rewound. A step written under a number another process used fails
   instead of being swallowed.
6. **The app follows a chat's run from its next message in Code mode** and
   lets it go only once a turn has ended and the runtime has said nothing
   for ten minutes (no beginning, end or turn end); a stale call is ended by
   that check. An open chat costs no watcher and holds no lock.
7. **No git the app or the CLI runs outside the jail runs anything a
   repository configures.** This holds for every such command, the shadow
   store's included (decision 2's "git runs without the person's global or
   system configuration" is enforced by the same factory). There is one
   factory (`code::repo_git`: `command`, `isolated`, `bare` and `bare_in`
   for the store's own folder, the latter switching off every filter
   driver the store's configuration or the global one defines, as `command`
   does): system and global configuration ignored (the person's
   global ignore file is read apart, rule 8), and every command killed,
   with its whole process group, past its limit (30 seconds; ten minutes for
   a store's `gc`), so a FIFO planted where git reads (a `.gitignore`, a
   `.gitattributes`) fails a snapshot instead of holding it and the store's
   lock for ever; what such a failed beginning was followed by is
   uncertain, never by hand. **The working tree of every git the app runs
   comes from the granted folder, never from the repository's
   configuration** (sixth pass): the agent can write `core.worktree ~` into
   `.git/config` and index `.ssh/id_ed25519`, and a diff over that working
   tree copied the key into the council's evidence. The app finds the
   repository itself (`repo_git::locate`: the nearest folder upward with a
   `.git` entry, a folder or a `gitdir:` file, its `commondir` read without
   following a link) and sets `GIT_DIR` and `GIT_WORK_TREE` explicitly on
   `command`, `isolated` and every view, which overrides `core.worktree`;
   and every diff, status or listing of the person's repository passes
   `-- .` run from the granted folder, so a granted subfolder's evidence
   stops at the subfolder. A repository nested in the folder is opaque:
   `add` would go into one whose gitlink sits in the index and run what its
   own configuration names, and record file by file one that was a tracked
   folder before the agent ran `git init` in it; no configuration stops
   either. So before each `add` the store finds every nested repository
   from its `.git` entry (on the way to any name its index holds, read
   through descriptors), takes its entries and any gitlink out of the index
   and excludes it, and drops any gitlink `add` made after it. The list is
   kept in the store (`nested.txt`), so a store reopened knows it before its
   first snapshot. A nested repository is in no tree written from the
   snapshot that finds it on (a tree written before it became one keeps
   the files it had then), never restored into (nor is any name under a
   folder that holds a `.git` entry at the rewind), and named in the
   rewind's report (`nestedRepositories`). Files of the person's repository the app
   reads (an index, an `info/exclude`), and files of the folder it reads for
   the review or for the council's evidence, are read without following a
   link (on the way or at the name) and without waiting on a FIFO: a link to
   a key outside never brings the key into a store the jail can read, nor
   to the reviewing models. A walk of the folder (the legacy review without
   git, the council's evidence without git) lists it through descriptors,
   each folder opened from its parent without following a link
   (`confined::Root::visit`), so a folder swapped for a link during the
   walk is never entered and no name reported stands for a file outside.
   Every command aimed at the person's repository overrides each setting that starts
   a program (`core.fsmonitor`, hooks, `core.sshCommand`, transports) in the
   command's own scope, through `GIT_CONFIG_COUNT` and its numbered key and
   value variables. Overriding filter drivers by name leaves a race (a
   driver added after the listing) and `$GIT_DIR/info/attributes`, which
   git reads whatever `--attr-source` or `GIT_ATTR_SOURCE` say (checked with
   git 2.50). So the commands that can run a filter (a diff or a status
   against the working tree, a filtered read: the legacy review, the
   council's evidence) run in a *view*: a git folder of the app's own whose
   configuration defines no driver and which has no `info/attributes`,
   borrowing the repository's objects, a copy of its index and of its
   `info/exclude`, over its working tree, with `.gitattributes` read from
   the empty tree (`GIT_ATTR_SOURCE`, git 2.40 or later; older, the variable
   is ignored and the working tree's attributes are read, but no driver
   exists for them to name) and `core.attributesFile` on `/dev/null`. The
   other commands (rev-parse, ls-files, check-attr, config) start no filter.
   No command ever goes into a submodule (`diff.ignoreSubmodules=all` and
   `status.submoduleSummary=false` on every one, `--ignore-submodules=all`
   on each diff and status, `submodule.recurse=false`): git would run a
   child git there with the submodule's own configuration and attributes,
   which the agent can write. The view is made under the app's data folder
   (`code-git-views/`, owner only), which no write root of the jail spans,
   never in a temporary folder; it is removed after its command, and views
   a dead process left are removed later. Its index and `info/exclude` are
   copied only when they are regular files, read without following a link
   or waiting on a FIFO. A file routed to a filter driver is not put back by
   the legacy review.
8. **The person's global ignore file applies** to the store, read once.
9. **The stores are never the agent's to write.** The CLI resolves its
   `--data-dir` before making anything in it (made absolute, its deepest
   existing ancestor canonicalized and the rest added back, so `/tmp/new`
   is `/private/tmp/new`; refused when nothing resolves) and refuses one
   under a write root of the jail (`/tmp`, `$TMPDIR`) or in the working
   folder or equal to it, and its
   profile denies writing `code-timeline/` and `code-git-views/` by name,
   after every grant, as it does the app's runtime.
10. **One ceiling over the stores that may be pruned.** A maintenance pass
   runs when a run starts and ends, in the app and in the CLI alike; while
   the stores it may prune weigh more than 2 GiB together it drops the
   oldest run's steps wherever they are, never a run a process follows or
   is rewinding, and stops when nothing is left to drop. A store another
   process follows is skipped at once, and a store this process follows is
   only packed: neither is pruned nor counted. The pass holds one store's
   lock at a time, for that store's own work. The app's
   `code_timeline_store_size` command says what the stores weigh.
11. **Borrowed content is copied in.** The repository's objects are lent per
    command (`GIT_ALTERNATE_OBJECT_DIRECTORIES`), so the store can tell what
    it holds itself; at step 0 and at every step, a blob of a changed file
    the store only borrows is copied into a kept pack of its own. A file
    whose content is gone anyway is reported (`gone`).
12. **The token never travels in an environment.** For each agent runtime
    it spawns (`hermes dashboard`, the process that runs tools), the app
    writes a file of its own, owner only, under the runtime's home: the
    address and a token issued for that spawn. The environment carries only
    the file's path; the plugin reads the file when the runtime loads it,
    before any tool runs, deletes it and keeps the token in memory, so
    neither a command of the agent nor a `ps eww` of the runtime sees it.
    `hermes dashboard` discovers its plugins when it starts
    (`hermes_cli/main.py`, `cmd_dashboard`), so the file lives for the few
    seconds of that start; other Hermes processes load plugins when they
    need them, and a helper spawn gets no file. A file still there when the
    next runtime of the same home is spawned is deleted and its token
    revoked. The coordinates folder is opened by descriptor (a link planted
    there is replaced by a real folder). What the plugin read survives a
    reload of the plugins (`discover_and_load(force=True)`): it is kept in a
    private module outside the reloaded one.
13. **Every tool is framed but the ones that cannot write**, an explicit
    list verified in the pinned runtime's source (`read_file`,
    `search_files`, `session_search`, `clarify`, `todo`, `memory`,
    `skills_list`, `skill_view`, `read_terminal`, `web_search`,
    `web_extract`, `vision_analyze`, `video_analyze`) plus `delegate_task`,
    whose children run in the same process through the same middleware and
    have their own calls framed, and the tools of the fork's own MCP servers
    read and found to write nothing in the folder (`june_context`,
    `june_personal`, `june_web`, `june_media`, `june_studio`; a test holds
    the list to the tools their scripts declare). Any other MCP tool,
    `june_browser`'s included, or a tool a runtime update adds, is framed. A beginning waits up to 30 seconds (the turn waits on
    the tool anyway), and beginnings that waited on one snapshot share it.
    Measured on this machine: a write call costs about 100 ms (p50, p95
    105 ms) on a repository of 2,000 files and about 155 ms (p95 166 ms) on
    this repository's own working tree (3,871 tracked files, its ignored
    `node_modules` beside them); a beginning alone 33 and 59 ms; an
    unframed call nothing.
14. **The recomputed strategy is the runtime's**, read the way the runtime
    reads and, for a V4A patch, validated and applied in its order, the
    context-hint fallback included. A test compares the two on a corpus, against the installed pinned runtime when
    there is one and always against the files of the pinned source vendored
    in `src-tauri/tests/fixtures/hermes-pinned/` (MIT, commit 3ef6bbd2,
    sha256 of each file checked against the installed runtime, the commit
    checked against the one the app pins), so it runs in CI, on Python 3.12
    (`actions/setup-python`; below 3.10 the test fails, it never skips).
15. **Windows.** A process is alive while its handle's exit code is
    `STILL_ACTIVE`; a background process whose pid is unknown counts as
    alive for thirty minutes, not for the rest of the run.

## Addendum 2026-10-25: what "every step is reversible" means exactly

The P1 gate says every step of the test suite is reversible. Exactly: a
step is reversible **by default** for every call whose end the app received
(with the exceptions this record already lists: a file changed by hand
since is kept, a large untracked or ignored file is outside the timeline),
and **on request** (`includeUncertain`) for a call whose end was lost (its
turn ended, its runtime went, or it lived past the window limit): the
files of such a step may hold what the person wrote while the end was
lost, so they are uncertain, kept by a default rewind (ADR-0125 addendum).
The interface offers that request with the rewind rail (C2.3).

## Addendum 2026-10-26: an inventory of what git reads, and views for everything

Seven audits found seven vectors of one family: git, run by the app outside
the jail, trusted something in the person's repository that the agent can
write. Patching each vector by name kept leaving the next one. So the method
changed: list everything git reads that the agent can write, decide for each
what the app does, and remove the ways in that are not needed.

**The rule since.** No git command the app or the CLI runs outside the jail
reads the person's configuration, index or refs. Every command on the
person's repository runs in a view (`repo_git::View`), whose configuration,
`HEAD` and index the app writes. The index is rebuilt from the commit by
`read-tree`, which refuses a name with `..`, an absolute one or one entering
`.git`. The commit is resolved by the app from the refs files
(`repo_git::head_of`). Only the objects are borrowed. The shadow store never
seeds itself from the person's index: its first snapshot hashes the folder
itself (measured on this repository, 3,683 tracked files: 0.79 s instead of
0.03 s, once per store). `command` and `isolated`, which ran git with the
repository's own configuration minus a list of overrides, are gone.
Every command has `GIT_DIR` set: a view, the store, or a path under the null
device, which cannot be a folder. So "`GIT_DIR` and `GIT_WORK_TREE` explicit
everywhere" now holds without exception. Git never discovers a repository by
itself, and a repository the app will not read (`locate` is `None`) fails
closed: the review and the council treat the folder as one without git.

**Why rebuild the view's index rather than validate the person's.**
Validating names (`ls-files -z` checked against `relative_name`) closes `..`.
It leaves the rest of what an index carries that the agent chooses: stat data
that makes git skip reading a file, `skip-worktree` and `assume-unchanged`
flags that hide a change from the evidence, a split index naming a shared
index elsewhere, untracked-cache and fsmonitor extensions. Rebuilding drops
all of them at once. The cost is that the first diff in a view hashes every
tracked file (measured here: 1.4 s for 3,683 files, then 0.06 s), so the
council runs its three commands in one view. A file the person staged but
never committed is listed as new, not as a diff, which is the same evidence.

**The inventory.** Each row lists an input the agent can write, what git did
with it, the risk, what the app does now, and the test that holds it. A row
without a test is one where the input no longer reaches any git the app
runs.

| Input the agent can write | Read by | Risk | What the app does | Test |
|---|---|---|---|---|
| `.git` entry: a folder, a `gitdir:` file, a link | `locate` (app) | git dir and working tree elsewhere | A link or non-UTF-8 file is refused. A `gitdir:` outside the working tree is accepted only for a linked worktree (its `gitdir` names this `.git` back) or a submodule (under an enclosing `.git/modules/`) | `no_repository_layout_moves_the_working_tree_out` (v1 to v3), `an_unreadable_git_entry_fails_closed`, `a_linked_worktree_reads_the_common_folders_exclusions` |
| `commondir` | `locate` (app) | objects and excludes of another repository | Accepted only as a linked worktree's (`<common>/worktrees/<name>`) | `no_repository_layout_moves_the_working_tree_out` (v4) |
| `.git/config`, `config.worktree`, `include`/`includeIf`, `core.worktree`, `core.bare`, filters, `core.fsmonitor`, hooks path, `core.sshCommand`, textconv, `diff.external`, `core.excludesFile`, `core.attributesFile` | was git, through `command`/`isolated` | runs a program, moves the working tree, reads a file outside as ignore rules | Never read by git: the view writes its own configuration. The app reads only an `objectformat` line, as text, for an unborn branch | `no_repository_layout_moves_the_working_tree_out` (v5, v6, v9), `a_core_worktree_the_agent_wrote_never_moves_the_working_tree`, `no_program_the_repository_configures_ever_runs`, `a_driver_added_after_the_listing_never_runs_in_a_view` |
| index: names (`..`, absolute, `.git`) | was copied into the view and used to seed the store | a diff reads a file outside; the store hashes it | Never read. The view's index comes from `read-tree HEAD`; the store starts empty | `a_forged_index_name_that_climbs_out_reads_no_file_outside`, `the_store_never_seeds_from_the_persons_index` |
| index: gitlinks, flags, stat data, extensions (split, untracked cache, fsmonitor, sparse) | as above | hides changes, routes into a submodule, names a file elsewhere | Never read (same as above) | same two tests (the view's index carries none of them) |
| `HEAD`, loose refs, `packed-refs` | was `rev-parse` | a symref through a link or out of the folder | Resolved by the app: `ref:` only to a plain `refs/...` name in the common folder, followed four times at most, every file read without following a link | `refs_and_alternates_never_lead_outside` |
| `refs/replace/` | git on every object read | one object read as another | `GIT_NO_REPLACE_OBJECTS`, and a view has no refs of the repository's | none needed: the view's refs are its own |
| objects (trees with any name) | `read-tree`, diff, `cat-file` | a tree naming `..` or `.git` | `read-tree` refuses the name and the view is `None` | `a_tree_with_a_name_out_of_the_folder_opens_no_view` |
| `objects/info/alternates` | git, through the borrowed objects | objects of any repository it names | The repository is refused | `refs_and_alternates_never_lead_outside` |
| `info/attributes` | git in the repository's git dir | routes files to a filter | Never read: the view's git dir is its own | `a_driver_added_after_the_listing_never_runs_in_a_view` |
| `info/exclude` | copied into the view; read by the store | none beyond what is listed; a link or FIFO | Copied from the common folder (where git keeps it for a linked worktree) only as a regular file, never followed or waited on | `a_view_lives_outside_every_write_root_of_the_jail` (FIFO), `a_link_in_the_repository_never_carries_a_secret_into_the_store`, `a_linked_worktree_reads_the_common_folders_exclusions` |
| `info/grafts`, `shallow` | history walks | different history | Never read (the view's git dir is its own), and no command here walks history | none needed |
| hooks | git, on index writes | runs a program | `core.hooksPath` on the null device; the view has no hooks | `a_tracked_folder_that_becomes_a_repository_is_left_alone` |
| `.gitattributes` in the tree | the view, the store's `add` | filters, `ident`, `eol` rewriting what is recorded | `GIT_ATTR_SOURCE` on the empty tree and `core.attributesFile` on the null device, in views and in the store | `the_store_records_bytes_whatever_the_attributes_say`, `a_filter_defined_in_the_store_configuration_never_runs` |
| `.gitignore` in the tree | listings | none: decides only which names inside are listed | Read as git reads it | none needed |
| `.gitmodules`, a nested repository | diff and status | a child git with its own configuration | `--ignore-submodules=all`, `submodule.recurse=false`; nested repositories found from their `.git` entry and left out of the store | `a_filter_planted_in_a_submodule_never_runs`, `a_tracked_folder_that_becomes_a_repository_is_left_alone` |
| the working tree: names, links, FIFOs | diff, `add`, the review's and the council's walks | reads through a link; waits forever | Index names come only from `read-tree` or the store's own `add`; git does not follow a link on the leading path; walks go through descriptors; every git command has a time limit | `no_repository_layout_moves_the_working_tree_out` (v8), `a_walk_raced_by_a_swapped_folder_lists_nothing_outside`, `a_fifo_in_the_folder_makes_a_snapshot_fail_in_time_not_hang` |
| the current folder | git discovery | finds the agent's repository | `GIT_DIR` is always set | `an_unreadable_git_entry_fails_closed` |
| the person's global configuration | views with `global` | none from the agent (not writable by it) | Its filter drivers are switched off by name | `no_program_the_repository_configures_ever_runs` |

**Promises made exact.** The sixth-pass sentence "no name reported stands for
a file outside" holds for the walks (descriptors) and for git's listings,
because their names now come from the view's own index or from git's walk of
the working tree. Neither ever reads the person's index. "`GIT_DIR` and
`GIT_WORK_TREE` explicit" now holds for every command (see the rule above).
`GIT_WORK_TREE` is set wherever a working tree is read. The few commands that
need none (`config --global`, the store's `init`) carry an explicit
`GIT_DIR`.

## Addendum 2026-10-31: no link under `.git`, objects of the view's own, a first snapshot that may take its time

The inventory above closed the configuration and the index. The eighth audit
found the next layer: a link *in the middle* of a path under `.git`. Making
`.git/refs` a link to the refs of a repository the jail cannot read, and
`.git/objects/pack` a link to its packs, made the app resolve that
repository's commit and read its objects. Opening only the last component
without following it (`O_NOFOLLOW`) had left every folder on the way open to
the swap. An `alternates` file checked once when the repository was located
could also be written afterwards and followed by every later command.

**The rule since.**

- Everything the app reads under the git folder is reached through
  descriptors from the top of the working tree (`confined::Root`, no link at
  any level): `HEAD`, refs, `packed-refs`, `commondir`, `info/exclude`,
  `info/attributes`, the configuration's `objectformat` line.
- A repository with a link anywhere under `objects/` or `refs/`, an
  `objects/info/alternates`, or a `reftable` folder is refused
  (`repo_git::Refusal`). The review and the council then compare with the
  files and say so in one line (`unsafe_layout`, `reftable`).
- **A view holds its own objects.** When it opens, it hard-links the
  repository's object files into its own `objects/`: loose objects and packs
  (`.pack`, `.idx`, `.rev`), each reached through descriptors and linked
  only as a regular file, checked again once linked. Nothing of
  `objects/info/` is taken (no alternates, commit graphs or `packs` file) and
  no multi-pack index. A link or an alternates file written after that never
  reaches the view, whose objects are entries of its own folder.
- Measured on this repository (3,212 loose objects, 36 pack files; a debug
  build, `measure_opening_a_view`), opening a view (the layout checked, the
  objects linked, the index built) takes about 1.0 s. Its first diff then
  takes 0.4 to 1.2 s. On another volume, where a
  hard link is impossible (`EXDEV`), the view borrows the objects in place
  and checks the layout again immediately before each command. A failed
  check points the command at no repository at all. The race that remains in
  that case lasts from the check to git opening the files.
- **The shadow store no longer borrows the repository's objects.** Every
  blob it names, its own `add` wrote, hashed from the folder's files. The
  cost was measured on this repository: the first snapshot writes 38 MB of
  loose objects (2.75 s, against 0.84 s when borrowing). In exchange, a step
  can no longer lose its content to a `gc` of the person's, and the
  rescue-pack mechanism (decision 11) has nothing left to rescue in new
  stores.
- **A first snapshot has its own limit** (`FIRST_SNAPSHOT_LIMIT`, ten
  minutes), because it hashes and writes every file. Measured on this
  machine with 2 KB files, 500 per folder: 40,000 files took 46.2 s (store
  157 MB of loose objects), and 100,000 files took 65.4 s (393 MB). The next
  snapshot, with one file changed, took 0.15 s and 0.39 s. Reaching the
  limit says "Taking a first snapshot of this large folder took too long",
  not a FIFO. What the failed beginning was followed by is uncertain, as
  before.
- A git of the store killed by its limit leaves the store's own
  `index.lock`. The next snapshot removes it, when this process holds the
  store's mutex and no other process holds the store's lock. It never
  touches the person's repository.
- The rebuilt folders (`node_modules`, `target`, `dist`, `build`, `.venv`
  and the rest of `REBUILT_DIRS`) stay out in a repository too, unless the
  repository tracks files in one of them.
- **Git's output has a ceiling.** It is 64 MiB by default and set per use:
  1 MiB for the evidence's stat, 16 MiB for its diff and listings, the
  review's file size for a `cat-file`, 1 GiB for the store. Past it, git and
  its process group are killed, and the caller reports the output as too
  large (`FileTooLarge`). The evidence then names the section as not read.
- **Filters are read by the app, never run.** A view reads attributes from
  the empty tree, so git's own `check-attr` there answers that no file is
  filtered. That had silently disabled the legacy review's Git LFS guard.
  `code::attributes` reads the working tree's `.gitattributes` from the top
  down to the file's folder, then `info/attributes`, through descriptors,
  with git's precedence and macros. The person's global attributes file is
  not read. A filtered file is refused by Revert (`code_review_filtered`).
  In the council's evidence it is left out of the diff (pathspec
  `:(exclude,literal)`) and named in `<filtered_files>`: a pointer compared
  with the real file would always read as changed.

**Rows added to the inventory.**

| Input the agent can write | Read by | Risk | What the app does | Test |
|---|---|---|---|---|
| a link in the middle of a path under `.git` (`refs` → elsewhere, `objects/pack` → elsewhere) | `HEAD` resolution, views, the store | another repository's commit and objects | Descriptors from the top, no link at any level; any link under `objects/` or `refs/` refuses the repository | `a_link_in_the_middle_of_the_git_folder_refuses_the_repository` |
| `objects/` after the check (pack swapped for a link, `alternates` written later) | every later command | objects of any repository | The view's objects are hard links of its own; on another volume, a check before each command; the store never borrows | `a_view_never_reads_objects_linked_in_after_it_opened`, `a_borrowing_view_checks_the_layout_before_each_command`, `the_store_never_reads_objects_linked_into_the_repository` |
| `objects/info/` (`alternates`, commit graphs, `packs`), `multi-pack-index` | git, when borrowing | other objects, a forged graph | Never linked into a view; `alternates` refuses the repository | same tests |
| `reftable/` | `HEAD` resolution | a repository read as unborn, all files new | Refused with its own reason | `a_reftable_is_refused_with_its_reason` |
| the size of what git prints (a large, compressible blob) | every reader | memory, time | A ceiling per use, git killed past it | `an_output_over_its_ceiling_is_cut_and_said`, `filtered_files_are_named_and_a_huge_diff_is_not_read` |
| `.gitattributes`, `info/attributes` (filters) | the legacy review's guard, the evidence | a pointer written back, or compared as a change | Read by the app, never run | `a_file_routed_to_a_filter_is_never_put_back_as_its_pointer`, `filtered_files_are_named_and_a_huge_diff_is_not_read` |
| the store's `index.lock` left by a killed git | the store | every later snapshot fails | Removed when no git of the store runs | `an_orphan_index_lock_of_the_store_is_cleared_and_a_slow_first_snapshot_says_so` |

## Addendum 2026-10-31: the run's guards (lot C1.6)

The timeline still observes and never intercepts (decision 1). The same
plugin and the same service now carry a second, separate concern that does
refuse calls: the run's guards. They live apart from the timeline
(`src-tauri/src/code/guard/`, the plugin's second file `guards.py`, the
service's `/guard/*` routes), are registered per run under the session it
follows, and exist for a plan run too, which has no timeline.

**What the pinned runtime already did (Hermes 0.19, commit `3ef6bbd2`, read
in `agent/tool_guardrails.py`, `agent/tool_executor.py`,
`tools/tool_result_storage.py`, `tui_gateway/server.py`).**

- Loop guardrails (`tool_loop_guardrails`): over a whole turn, **not in a
  row**, identical calls that *fail*, failures of one tool whatever the
  arguments, and read-only calls (`read_file`, `search_files`, web reads)
  that return the *same result*. A count is reset only by a success of the
  same call (`tool_guardrails.py`, `after_call`), never by another call in
  between.
  Warnings are on by default; the hard stops (refuse the call and end the
  turn with a controlled answer, `guardrail_block`) are opt-in, at 5, 8 and
  5. Nothing counts identical calls that succeed: the same command run again
  and again, the same file written again, which is what a model in a loop
  mostly does. A call a plugin refuses is not counted by them either.
- Large results (`tool_result_storage`): above 100,000 characters for one
  result, or 200,000 for a turn's (less for a small window), the full text is
  written to `$TMPDIR/hermes-results/<call id made safe>.txt` and the model
  gets a preview and the path. The path is only in the tool message; the
  gateway's `tool.complete` is emitted before the file is written.
- No budget of any kind per run; `session.steer` adds text to the next tool
  result without stopping the turn.

**Decisions.**

1. **The runtime's guardrails keep the values it ships: warnings on, hard
   stops off.** Every runtime the app or the CLI starts gets
   `tool_loop_guardrails` written out at those values (`hard_stop_enabled:
   false`, 2/3/2 to warn, 5/8/5 to stop), so a runtime update does not
   change them unseen. A first version of this lot switched the hard stops
   on at 2; an audit reproduced what that does: counted over the turn,
   "run the tests, fix, run the tests" was stopped at the third run of the
   failing tests (the patches in between do not reset the count), and an
   ordinary chat that read the same page or search twice was stopped too.
   The repetition worth refusing is identical calls in a row, decision 2.
   Tested on the runtime's own parser and controller, installed or vendored
   (`the_runtime_keeps_its_hard_stops_off_and_test_fix_test_runs`).
2. **What the runtime misses, the plugin asks the app.** Before every call of
   a session a run follows, `pre_tool_call` sends the tool and a hash of its
   arguments, normalized as the runtime's guardrails normalize them, to
   `/guard/check`. The third call **in a row** with the same tool and
   arguments in one turn of one session is refused: its result is a message
   telling the agent it was not run and what to do instead, and a
   `loop.detected` event goes to the run. In a row, as opencode's
   `doom_loop` counts: "run the tests, fix, run the tests" repeats a command
   that the change in between made worth running. Waiting on a background
   process (`process`) and asking the person (`clarify`) never count. A
   delegated child counts its own calls. If the agent goes on, the fifth
   identical call asks the driver to stop the turn: the CLI interrupts it
   (`run.finished` `failed`, "kept repeating"); the app shows the card and
   leaves the stop to the person until the run bar of C2.5. A session no run
   follows (an ordinary chat) is answered "allow" at once and keeps decision
   1 only.
3. **Refuse, do not ask.** opencode asks the person before a fourth
   identical call. Here the call is refused and the agent told why. The
   runtime's approval gate holds the agent thread and turns silence into a
   refusal after `approvals.timeout` (60 s); the CLI has no one to ask; and a
   refusal costs nothing while a question stops the work. The person who
   wants the repetition says so in the next message.
4. **The budget ends a turn with an answer, not in the middle of a call.**
   Once a run's spending reaches its budget, every call is refused with the
   instruction to conclude now with what is done and what is left
   (`WRAP_UP_MESSAGE`), the CLI also steers the agent at once
   (`session.steer`), and a `budget.reached` event is written. The turn ends
   on the agent's answer, which `run.finished` carries as `remaining`. If the
   agent keeps calling tools (three refused calls), takes three more
   completions, or 180 seconds, the CLI interrupts the turn. The app does
   the same from Rust, for every run it follows whether or not its chat is
   on screen: when the guard's news calls for it (the budget just reached:
   steer; three refused completions, three completions past the budget, or
   the fifth identical call in a row: stop), the app opens its own client on
   each of its runtimes' gateways, finds the live session whose stored id is
   the run's (`session.active_list`, `session_key`), and sends
   `session.steer` then `session.interrupt` (`code/guard/act.rs`). The run's
   own session is looked for as it last reported, then its parents, then
   the session the run follows: a compression gives the live session a new
   stored id whose parent is the old one; of two live sessions with one
   stored id the one with a turn under way is chosen; none found is logged.
   `session.interrupt` also drops a message the person sent while the turn
   ran (the runtime clears its queue): the plugin reads, in the runtime's
   own process, whether the gateway holds one for the session
   (`tui_gateway.server._sessions`, `queued_prompt`) and reports it with
   each call and completion; only when one waited does the stop add a card
   telling the person to send it again. Resending it ourselves was left out:
   the queued text cannot be read without attaching to the session (the
   gateway's `session.activate` takes over its transport), and a resend
   racing the queue's own drain could run it twice. The
   window only shows the cards, which the guard keeps (its last ten pieces
   of news) for a window that opens the chat later. Refusals are counted
   by completion (the runtime's request id), not by call: the completion
   that crosses the budget with three reads at once is one refusal, so the
   agent still gets its chance to conclude. Each turn of the run's own
   session starts those counts over, noticed at its first completion (the
   request id `<turn>:api:<n>` the plugin reports with the usage, which
   comes before any call is checked) or its first call; the budget and what
   was spent stay. A delegated child's completions (the runtime's
   `subagent` platform) and the runtime's background review's (the fork
   `agent/background_review.py` starts every few turns with the session id
   and platform of the agent it reviews; the plugin knows it by the thread
   tool whitelist that fork alone sets) neither start a turn nor count
   toward stopping one. The run budget
   is therefore exceeded by the wrap-up's completions at most (three), plus
   what was in flight, not by one completion as before; CONTEXT.md says so.
5. **The CLI meters on the `/v1` rail.** On the default `/router` rail the
   backend withdraws `stream_options` (a router market refuses it,
   `june-api/crates/providers/src/venice.rs`), so a streamed completion
   brings no usage and nothing can be metered. The CLI starts a backend of
   its own, so it points it at the `/v1` rail
   (`settings::catalog_base_url_of`): every completion's usage and the
   operator's cost come back. The router's choice of the cheapest market for
   each request is lost for those runs (they are served by the Carpe Diem
   market). A completion read to its end that still carries no usage stops
   the run at once, as an unpriced one does (`budget_unenforceable`),
   instead of running unmetered; a stream cut halfway (an interrupt, a lost
   connection) does not accuse the rail and only makes the cost incomplete
   (`usage_missing_streams` apart from `unmetered_streams` in the ledger). The app cannot do this per run: one sidecar serves
   every chat, its rail is the person's setting, and choosing it per request
   would mean a change in `june-api`, which this lot does not make.
6. **The app prices its runs from the completions' token counts, or
   estimates them, and says which.** One app
   process serves every chat, so its ledger of what the operator billed
   (`carpe_diem::cache_stats`) cannot be split by run. The plugin's
   `post_api_request` reports each completion's tokens, as the runtime
   normalized them from the stream's usage, with its session; the app prices
   them with the operator's own table (`carpe_diem_text_pricing`, the one the
   usage panel uses, read every 15 minutes), cached prompt tokens at the cache
   rate. On the `/router` rail a completion has no usage: the plugin then
   estimates its tokens, four characters to a token, from the request's
   messages (`pre_api_request`'s `request_char_count`) and its tool schemas
   (measured in the hook's `request` view of the call: about 47,000
   characters, two thirds of a coding request), and the answer's text,
   reasoning when the provider returns it, and tool call arguments; what
   the previous request of the same session sent is counted as served from
   the operator's cache (a conversation resends its prefix) and priced at
   the cache rate, "previous" meaning the last request that came back, so a
   retry of a failed one is not counted as cached by itself; and it reports the completion as not metered; the
   app's `usage` event says `estimated: true`, the budget shows "≈", and a
   card says the amount is not what was billed. A completion with neither
   usage nor estimate is said once: the budget is not applied. When the
   price table cannot be read, that is not a model without a price: the
   completion waits for the table (by model, bounded), a card says prices
   are unavailable, and a read is retried after 30 seconds. A model the
   table does not price is said once and does not stop the
   run (the CLI, which reads the operator's own cost, still stops on an
   unpriced completion). The budget and what was spent are on the run's row
   (`code_runs.budget_usd`, `spent_usd`). The default is **$2.00**: a handful
   of bench tasks at their measured cost (ADR-0122: $0.18 to $0.50 each on
   kimi-k2-7-code), short of a runaway on a large model. It is set beside
   Code mode's buttons until the run bar of C2.5 holds it.
7. **A kept output is found by its call, and read confined.** The plugin
   reads the conversation the runtime is about to send (`pre_api_request`,
   and `post_llm_call` at the end of a turn) for results it replaced with
   `<persisted-output>`, and reports each once: `tool.output_saved` (call id,
   path, length). The app shows the file from the tool row ("See the full
   output"): the name is rebuilt from the call id with the runtime's own rule
   (`_safe_result_filename`, tested on its outputs), never taken from text;
   the folder and the file are opened without following a link; only a
   regular file is read, and at most 1 MiB of it. The folder is the
   runtime's `$TMPDIR`, which it inherits from the app, not its home; on
   Windows the runtime uses `HERMES_HOME/cache/terminal` instead
   (`LocalEnvironment.get_temp_dir`), and the app reads it there.
8. **Fail open, as the timeline does.** Without the service, or past 2
   seconds, a call runs; decision 1 remains.

**Calibrated once, free.** The played backend logged what the runtime
sends for the paid budget run's task (`calibrate` scenario, same model id,
same prompt): 24,096 characters of messages and 47,057 of tool schemas on
the first request, 17,788 tokens estimated. The operator counted 17,995 for
that request in the paid run, then 18,253, 18,457 and 18,720 for the next
three, against 17,966, 18,144 and 18,322 estimated: the tokens are
estimated 1 to 2 % low. Without the schemas the first estimate was 6,024,
two thirds short. The cache is estimated too: the paid run had 98 % of its
later prompts cached, and pricing every prompt token at the full input rate
made the estimate up to about four times the bill, so the default $2 stopped
an ordinary run of some fifty steps (about $0.60 billed). With the previous
request counted as cached, the auditor's simulation of that run
(kimi-k2-7-code prices, the prompt growing 2,000 tokens a step) is estimated
at $0.605 against $0.591 billed, 2.4 % over (tested to stay under 30 %). What
the estimate still leaves out: reasoning a provider bills but does not
return, a cache the operator did not hit, and the gap between four
characters and the model's own tokenizer.

**Not done here.** The budget sits beside Code mode's buttons until C2.5
gives the run a bar; on the default rail the app's figure is an estimate; a
terminal output longer than
50,000 characters still loses its middle before any of this sees it (C2.4);
a live tool row learns that its output was kept only in Code mode, where the
guards' news arrives.

**Measured.** Free first: `tests/code_guards_cli.rs` drives `subrosa-code
run` with the real runtime, jail and plugins against a played model
(`tests/fixtures/code_guard_backend.py`, which reports a price per completion
as the operator does), in six scenarios: refused at the third identical
call and changing course; refused and going on, stopped at the fifth; the
budget reached and the agent concluding with what is left; the budget
reached and the agent ignoring it, stopped after three refusals; a rail
that streams no usage, the run stopped at once with `budget_unenforceable`;
and five long results in one turn, the largest kept and reported with its
path.

Then one paid confirmation each, with the cheapest models that call tools
(2026-10-31, `openai-gpt-oss-120b` and `deepseek-v4-flash-0731`): asked to
run `echo ping` six times, the first model ran it twice, was refused the
third time (`loop.detected`, count 3) and answered that the guard stopped
it; with a budget of $0.002 the second wrote three of ten files, the budget
was reached while the third was being written, no call started after it,
and the turn ended on the agent's own account of what was left
(`run.finished.remaining`, exit 3, $0.0026 metered). The four paid runs of
the lot together moved the account's available credits from 81.14 to 80.16
(0.98 credits, other use of the key included). After the second pass the CLI chose the
`/v1` rail by itself (no wrapper): the same $0.002 run on
`deepseek-v4-flash-0731` was metered ($0.0034, six `usage` lines), reached
its budget and ended on the agent's account of what was left, for 0.34
credits.

**What Carpe Diem would need to provide** for the real amount on `/router`:
on a streamed `/router/chat/completions`, a last chunk with `usage`
(`prompt_tokens`, `completion_tokens`, `prompt_tokens_details.cached_tokens`)
and the operator's own `carpe_cost_usdc_micro`, whatever market served the
request, whether or not the client sent `stream_options` (the router strips
it before a market that refuses it and adds the usage from its own metering,
which it already has: every request is in the usage ledger with its cost);
and the same fields in the body of a buffered response. With that, the
app's estimate and the CLI's `/v1` detour go.

## Addendum 2026-11-01: git says which files are filtered, and a first step that starts from the commit

**Filters, as git reads them.** The app's own attributes reader (eighth pass)
reimplemented git and missed cases git handles:

- a name in another case on a case-insensitive file system;
- a quoted pattern;
- a macro defined further down, and a macro from `info/attributes`;
- a byte-order mark;
- the commit's attributes when the working tree's `.gitattributes` had been
  emptied.

That reader is gone. Since this addendum, `View::filtered` asks git,
`check-attr -z --stdin filter`, which reads attributes and never runs a
filter. It asks twice in the view, and a file is filtered when either answer
says so:

1. With `--source <the commit>`, so the commit's `.gitattributes` count
   whatever the working tree now says.
2. Against the working tree, with:
   - the repository's `info/attributes`, read through descriptors and copied
     into the view for that command only;
   - the person's global attributes file, copied;
   - `core.ignorecase` set to the platform's default (true on macOS and
     Windows).

The view's configuration defines no filter driver (the person's global ones
are switched off by name), so nothing runs in either command.

What remains:

- A case-sensitive volume on macOS is matched as if it were case-insensitive.
  The error lies on the safe side: a file is called filtered when it is not.
- When the two sources disagree because one unsets the attribute, the file
  still counts as filtered (the union). A file is never called unfiltered
  when either source filters it.

Revert refuses a filtered file (`code_review_filtered`). The legacy review
lists a filtered file it cannot read, without failing the whole list:

- it shows the file only when the file changed after the review started (by
  its modification time);
- it marks the file not revertible, with its reason (`notRevertible:
  "filtered"`, or `"too_large"`).

The council marks filtered files `skip-worktree` in the view's own index,
fed on stdin. `git diff` takes no `--pathspec-from-file`, and one exclusion
argument per file would hit the command-line limit. The diff then leaves
those files out, and the evidence names them.

**A first step that starts from the commit.** The store is now seeded with
the objects of the commit. In a view, `rev-list --objects --no-walk HEAD`
lists them (the commit, its trees and blobs, no history), `pack-objects`
packs them into a file of the store, and the store's own `index-pack` makes
that file a kept pack. It is one write, and the person's `gc` cannot take it
back. The first `add` still hashes every file, but it writes only what
differs from the commit.

Measured with `d3bench.sh`, in the same way as the earlier figures (2 KB
files, 500 per folder, a packed repository):

| Files | Pack | `index-pack` | First `add` | Total | Before seeding |
|---|---|---|---|---|---|
| 40,000 | 0.1 s | 0.5 s | 2.9 s | 3.5 s | 46.2 s |
| 100,000 | 0.2 s | 1.2 s | 12.3 s | 13.7 s | 65.4 s |

When the repository's own objects are loose (never packed), packing them
costs more: 13.4 s at 40,000 files, while an automatic `gc` was running.
When starting Code mode takes more than three seconds, the composer says
"Preparing the timeline for this folder" until the start finishes
(`useCodeModePreparing`).

**Smaller points.**

- The legacy review opens one view per listing, reused by every command. It
  used to open one or two per file, at about a second each.
- A fan-out folder or a loose object that an automatic `gc` removes while a
  view links the objects is skipped. Only a folder that is anything but a
  folder (a link) refuses the view.
- The rebuilt folders (`node_modules`, `target`, `dist`, `build`, `.venv`
  and the rest of `REBUILT_DIRS`) are excluded everywhere, in a repository
  too. Only a folder that holds a file the commit tracks is followed,
  through a negation anchored at that folder alone.
- What is therefore **not followed**: any rebuilt-named folder that the
  commit tracks nothing in, and that the repository does not ignore either,
  such as a new `build/` the agent creates. Its files are in no step, are
  never rewound, and do not appear in the review.

## Addendum 2026-11-01: filtered is the base commit's say, decided by content; a seed of the granted subtree

**What counts as filtered, and who decides.** Which files go through a
filter is decided by the commit the work started from (the review's base,
the council's recorded commit), and by nothing the agent can write since:

- `View::filtered` runs `check-attr --source <base>`, together with the
  person's global attributes file (a copy).
- The working tree's `.gitattributes` and the repository's `info/attributes`
  are never read for that decision.

The eighth and ninth passes did read them. With that, the agent could hide a
change of its own: a rule in `info/attributes` plus a backdated file hid it
from the legacy review, and a `*.rs filter=lfs` in the working tree took
changes out of the council's diff. A `git lfs untrack` committed during the
work could also make Revert write back a pointer.

Git skips a byte-order mark at the start of a working tree's attributes
file, but not in one read from a commit (checked with git 2.50). When a base
`.gitattributes` starts with one, the view writes a tree of its own in which
those files lack the mark, and git reads that tree instead. Git still
decides. The rule this replaces at the eighth pass (worktree and
`info/attributes`, union with the commit) is withdrawn.

**State is content, never date.** The legacy review used to decide by date
whether a file it cannot read (filtered, or too large) had changed. It now
decides by content:

- **A Git LFS file:** the base pointer names a size and a `sha256`, and the
  folder's file, read in a stream through descriptors, is compared with
  them.
- **A file too large to read here:** git hashes it in a stream
  (`hash-object --no-filters`, the file opened through descriptors), and the
  hash is compared with the base blob's id.
- **A file under any other filter:** its content cannot be compared, so it
  is always listed. It is never reverted.

**The council's evidence.** Every file the base routes to a filter is out of
the diff (`skip-worktree` in the view's own index), and each is named by
what a content comparison found:

- `<filtered_files>`: unchanged;
- `<filtered_changed>`: "changed, content not shown";
- `<filtered_not_compared>`: another filter, whose result cannot be compared.

None is left out in silence. When the attributes files differ from the base
(a `.gitattributes` under the folder changed, added or removed, or a
non-empty `info/attributes`), the evidence carries an `<attributes_warning>`
for the models. The review's panel and the verdict panel say it to the
person in one line (`attributesChanged`, and `code_repository_notice`
returning `attributes_changed`).

**Smaller points.**

- **Old git.** A git older than 2.40 has no `check-attr --source`. The
  review does not fail as a whole: each file whose filter cannot be told is
  listed, not revertible (`git_too_old`), and Revert says why.
- **A FIFO as `.gitattributes`.** Nothing reads the working tree's attributes
  any more, so a FIFO planted there holds nothing up.
- **The "Preparing" line** belongs to the chat being prepared: a new chat's
  composer shows it for a start made from its draft.

**The seed, bounded.**

- **Scope:** the first snapshot's seed holds only the blobs under the granted
  folder (`ls-tree -r -l <commit> -- .` from it), never a whole monorepo.
  The trees are written again by `write-tree`.
- **Time:** one deadline covers the whole seed.
- **Size:** past `SEED_CEILING` (512 MiB of blobs), the seed is skipped and
  logged, and the first `add` writes everything.
- **Lifetime:** the pack is no longer kept for life. Its blobs count in the
  store's size, and those no step names are pruned like the rest.
- **Where the objects come from:** the view's own object links, or the
  repository's objects borrowed in place under the per-command check when
  another volume forbids links (`EXDEV`).

## Addendum 2026-11-01: the base is the app's capture; no security decision reads an unchecked byte the agent writes

**The rule.** No security decision reads a byte the agent can write unless
the app has hashed it again first. The base of every comparison is the
app's own capture of the folder.

**Why.** The addendum "filtered is the base commit's say" (2026-11-01) promised that "what counts as filtered"
was the base commit's say. That promise was false, and it is withdrawn. The
base commit was read from the person's object store, and git does not check
an object against its name when it reads it. Measured with git 2.50:

- The agent rewrote the loose object of the base `.gitattributes` in place:
  `check-attr --source` went from `lfs` to `unspecified`.
- It rewrote the base blob of a file: `git diff HEAD` became empty.

Two more holes came from trusting the person's repository:

- With no base recorded, the council fell back to the agent's own `HEAD`. A
  `git init` plus a commit of the change hid it.
- A Git LFS pointer that was never fetched was reported as changed.

**The council compares the folder with the app's capture.**

- When the agent takes the mandate (`council_bind_session`), the app records
  the folder in its shadow store and pins it for the sitting
  (`council/<mandate>`). The shadow store (`code::timeline::Store`) is a walk
  of the folder's raw bytes, under the app's data folder, outside every root
  of the jail. The sitting's base is recorded as `snapshot:<tree>`, in the
  column that held a commit.
- The verdict records the folder again and compares the two trees of the
  store, raw bytes against raw bytes: the list of changed files, the stat
  and the patch (`Store::diff_text`, capped). Nothing of the person's `.git`
  is read: not its objects, not its `HEAD`, not its attributes.
- **A `git init` after the start changes nothing**, since the capture is the
  base.
- **A pointer never fetched is equal to itself**, so it is no change.
- **A rewritten object is never read.**
- **A sitting with no capture** (bound before this version, or whose capture
  failed) gathers no folder evidence. Its kind is `uncaptured`, and the
  seats are told that what changed cannot be established.
- **What the capture does not follow** (the store's own rules): files the
  repository ignores, the rebuilt folders, and untracked files over the size
  threshold. The seats are told.
- **The repository notice goes.** The verdict panel showed the repository
  notice and the attributes warning, which no longer bear on anything the
  council decides; both are removed.

**The legacy review (records from 1.97.0, without a timeline).** Revert
writes only one of two things:

1. bytes the app copied when the review started;
2. bytes of the base commit, with every object on the way rehashed and
   compared with its name (`View::verified_entry`): the commit, each tree
   down to the file, and the blob.

Whether that file goes through a filter is decided the same way. The
`.gitattributes` blobs found on the way are checked, then written to a
scratch folder of the view's, and git reads them there with the person's
global attributes file (`check-attr`, which runs nothing). A byte-order mark
is skipped there, as in any working tree. Bytes that are a Git LFS pointer
are never written back.

A mismatch refuses the Revert (`code_review_unverified`), whatever the
person's repository says. The legacy list (what changed, what is filtered)
still reads the repository's objects unchecked: it is information, labelled
as such in the code. What it gets wrong can hide or show a line, but it
never writes a byte.

**Smaller points.**

- **F1.** Hashing an LFS file in the legacy list has a deadline (one minute).
- **F2.** The council no longer uses `check-attr`, so git older than 2.40
  changes nothing there.
- **F4.** The egress test exempts only the exact text of a pointer's first
  line (`version https://git-lfs.github.com/spec/v1`), not its host.
- **F6.** The BOM-normalised attributes tree of the tenth pass is gone: it
  served the list only, and the decision now reads checked blobs.

## Addendum 2026-11-01: git under its own profile; what a capture leaves out is decided once

**Git under its own Seatbelt profile.** The store's `git add`, run outside
the jail, checks a file with `lstat` and then opens it without `O_NOFOLLOW`.
A link swapped in between the two is followed, so a file outside the folder
was read into the store. The agent can make that swap in a loop: measured,
the 363rd `add` read the outside file. From the store, its content reached
the council's evidence or a rewind.

No check the app makes before git starts can close a race inside git. The
kernel can. Every git the app runs on the folder, the store or a view
(`repo_git::base`, through `bare_in` and `View`) now runs under
`sandbox-exec`, with a profile made for that command (`repo_git_jail.rs`):

- **Reads:** file contents only from the paths the command names (the
  granted folder and its repository's top, the store, the view), git's own
  installation, the system, and git's configuration.
- **Writes:** only the store or the view.
- **Denied:** the network, Launch Services, and the credential stores of the
  runtime's profile by name.

A link swapped in during the race now points at something git cannot open,
and the file is left out. Test: 2,000 `add` against a swapping thread; the
secret never enters the store.

The cost is measured per command, over 200 runs:

| How git is run | Per command |
|---|---|
| Without a profile | 4.2 ms |
| Under the profile, with git's real binary (`git --exec-path`) | 10.8 ms (+6.7 ms) |
| Under the profile, through Apple's `xcrun` shim (`/usr/bin/git`) | 555 ms |

The app therefore resolves git's real binary once, and uses it.

On Windows and Linux there is no Seatbelt. Git runs as before, and only the
app's own checks remain: no link at any level under `.git`, files read
through descriptors, objects hashed again. The race in git's `add` stays
open there.

**What a capture leaves out is decided once, and frozen.** A snapshot leaves
out what the repository ignores, and those rules are files the agent writes:
a `.gitignore` in any folder, the repository's `info/exclude`. A `.gitignore`
saying `*` hides its own folder. Read again at each snapshot, those rules
let the agent hide a change from a later capture. So:

- **The list is fixed when the base is taken** (a run's step 0, a council's
  bind). It holds the paths ignored at that moment (`Store::freeze`, kept in
  the store under `frozen/`). A later snapshot (`snapshot_frozen`) records
  anything ignored since, whatever rule ignores it. The app's own exclusions
  remain: the rebuilt folders, untracked files over 10 MB, and nested
  repositories. This holds for the timeline's steps and the code review too,
  not only for the council.
- **At the bind**, the council also keeps the nested repositories, found from
  their `.git` entry, and a manifest of what was left out: path, size,
  modification time and inode, at most 20,000 entries, rebuilt folders
  skipped. At the verdict, the bind's tree is read into an index of its own,
  and the folder is snapshotted with the frozen list.
- **A repository that appeared since is never dropped in silence.** It is
  found by a walk through descriptors, and the evidence names it with its
  files: name, size, `sha256`, and whether each differs from the bind. The
  listing stops at 200 files and 64 MiB read.
- **A file left out at the bind** is named when it changed, never shown.
- **A file shaped like a secret is never shown:** environment files, keys and
  certificates, credentials, and dotfiles except a short list of known
  configuration. The evidence names it among the changed files
  (`council::capture::shaped_like_a_secret`).

The seats' provenance sentence says exactly that.

**Git 2.42.** `GIT_ATTR_SOURCE`, which keeps the store and the views from
reading the agent's `.gitattributes`, arrived in git 2.42; `check-attr
--source` arrived in 2.40. Below 2.42 the council makes no capture. The
sitting records why (`uncaptured:` and the reason), and the verdict says so.

F2 of the addendum "the base is the app's capture" (2026-11-01) is corrected: the council does not use
`check-attr`, but it does need 2.42.

**A capture that fails at the verdict** has its own kind (`capture_failed`)
and its reason, and the agent's reply is judged instead, with that reason in
front of it. No criterion can be satisfied without folder evidence.

**A sitting's capture is kept for fourteen days**
(`maintain::COUNCIL_RETENTION`) and counts in the stores' 2 GiB ceiling:

- past the retention, the next maintenance pass removes its pin, frozen list
  and record;
- over the ceiling, once no run can go, the oldest sitting goes;
- the frozen list of a pruned run goes with its steps.

## Addendum 2026-11-01: frozen file by file; the app's git reads no global configuration of the person

An independent audit of the addendum "git under its own profile" (2026-11-01) found three ways around it,
and four weak points. Each is closed at its cause.

**What is left out is frozen file by file.** `git ls-files --directory`
names a folder whose files are all ignored as one entry (`logs/`). Frozen
as a folder, it covered every file written into it later, including one no
rule of the start ignored (`logs/payload.sh`): the agent wrote it, then
ignored `logs/`, and the snapshot skipped it. The same happened in the
timeline without any new rule, because the store's own exclusions, written
when it opens, name `/logs/`. `Store::freeze` now expands each such folder
into its files, walked through descriptors (`Frozen::files`). A later
snapshot adds every file ignored now that the list does not hold, whatever
folder it is in and whatever rule ignores it. Two kinds of folder stay
whole (`Frozen::whole`): the rebuilt folders, and a folder holding more
than 100,000 files. The council's evidence names the second kind
(`<folders_left_out_whole>`): a file written into it since is not in the
capture, and the evidence says so.

**The manifest carries the inode change time.** Size, modification time and
inode can be kept by a rewrite of the same size followed by `utime`. The
change time (`st_ctime`) moves on every write and every `utime`, and only
the kernel sets it, so no process can put it back. One limit remains:
setting the system clock back needs administrator rights, which the jailed
agent does not have. The other limits are unchanged: the manifest stops at
20,000 entries (the evidence says it was cut), and a folder left out whole
is not in it.

**The app's git never reads the person's global configuration.** Under the
profile, git died (exit 128) on a `~/.gitconfig` that is a link into a
dotfiles folder, or that includes another file. The app then took the
person's global ignore file as absent, without saying so, so files they
ignore everywhere (`.env`, `.idea/`) entered the store. Now:

- Every git the app runs has `GIT_CONFIG_GLOBAL` set to the null device,
  or, in a view that must apply the person's ignore rules, to a file the
  view writes itself. That file names only an ignore file the view also
  writes.
- The app reads the person's configuration itself (`repo_git_global.rs`):
  `$XDG_CONFIG_HOME/git/config` (or `~/.config/git/config`), then
  `~/.gitconfig`. Links are followed. `[include] path` is followed five
  levels deep at most, and never outside the home folder; `[includeIf]` is
  not evaluated. From these files the app keeps `core.excludesFile` and
  `core.attributesFile`, or git's defaults under the XDG folder.
- What cannot be read is logged, and the council's evidence says it
  (`<capture_note>`). It is never taken as empty in silence.
- The profile no longer opens `~/.gitconfig` or `~/.config/git` to git.

**The weak points.**

- **Secret sections.** `without_secrets` matches each section of the patch
  to a changed path by its whole header, exactly as git writes it for that
  path, quoted or not. The changed paths come from `diff-tree -z`. A name
  holding ` b/` or a quote cannot mislead the match. A section whose header
  matches no changed path is taken out and named, so the match fails
  closed.
- **Escaping.** Everything the evidence puts inside its markup is escaped:
  names, attributes, the stat and the patch. A file named, or a line
  written, like one of the evidence's tags can neither open nor close one.
- **A run whose list cannot be frozen fails closed.** It is refused
  (`code_timeline_unfrozen`). A step whose frozen list is gone is not
  taken, and the call's changes stay uncertain. The same holds for the
  review's snapshots. No step falls back to the rules of the moment.
- **Retention counts from the end of a sitting.** It starts at the
  verdict's settlement (an `.ended` marker), and a retake clears the
  marker. A sitting still open is never pruned, neither by its retention
  nor by the ceiling. The exception is a sitting abandoned for 90 days
  (`maintain::COUNCIL_ABANDONED`), whose capture goes.

## Addendum 2026-11-01: what a snapshot cannot record is said, never dropped

The audit of the addendum "frozen file by file" (2026-11-01) found one cause behind four defects:
`add_newly_ignored` failed open. What it could not record, it dropped
without a word. Each defect is now closed at that cause.

**A folder past the cap is said, never dropped.** A snapshot looks into the
folders ignored since the start, file by file, up to 100,000 files for all
of them together and within the snapshot's own time limit. Past either, a
folder is returned as left out (`LeftOutWhy::OverCap`), never as an empty
list. A step whose snapshot left something out this way is uncertain: all
its files are marked uncertain, because a file it missed is recorded later,
by another step. The council's evidence and the review name the folder.
Adding such a folder whole was considered and rejected: its cost has no
bound, and an agent can make the folder as large as it likes.

**A path that disappears does not cancel the others.** `add --force
--pathspec-from-file` exited with 128 and added nothing as soon as one path
had vanished. Files are now added with `update-index --add --remove`, which
records a vanished path as gone. A path git cannot read is set aside and
the rest tried again, three times at most. What still cannot be added is
named (`NotAdded`), and the step is uncertain. It is never reported as a
success.

**File names come from git, never from a walk.** The store runs with
`core.precomposeunicode`, so git names files in NFC. A walk on macOS returns
the bytes a file was made with, often NFD, and an NFD `logs/café.sh` was
never added. The frozen list and the folders looked into are listed with
`git ls-files --others`. The council's manifest and its walks for
repositories compare names in NFC (`confined::nfc`, macOS only, since git
does not precompose names elsewhere).

**The agent's text is fenced, not escaped.** The stat, the patch and the
agent's reply sit between `<tag fence="...">` and `</tag fence="...">`. The
fence is 96 random bits, drawn for each block and drawn again while the
content holds it. The seats are told that only the matching fence closes a
block. The code inside stays byte for byte as written (`a < b` is not
rewritten as `a &lt; b`), and a line `</diff>` closes nothing. Names and
attributes the evidence's own markup carries are still escaped.

**Smaller points.**

- **Cost per step.** A step looks into a bounded number of files, within a
  bounded time, and skips the folders frozen whole. Measured on a
  repository whose ignored `.cache` holds 32,000 files frozen at the start:
  a step takes 284 ms against 155 ms without a frozen list, a median over 5
  rounds (`measure_a_step_with_a_large_ignored_cache`).
- **Folders frozen whole** are named by the review (`CodeReviewChanges.
  left_out`) as well as by the council.
- **Large files.** A file ignored since the start and over 10 MB is named
  (`Large`).
- **`[includeIf]`** in the person's configuration is reported as not
  evaluated.
- **The global configuration's problems** reach the review
  (`global_config_unread`), not only the council. In what a model reads, the
  home folder is written `~`.
- **Windows** has no `st_ctime` that the app reads (`Found::status_changed`
  is `None` there). The change-time guarantee of the addendum "frozen file by file" therefore does not hold on
  Windows: a same-size rewrite with its modification time put back goes
  unnoticed there.

## Addendum 2026-11-01: an unreadable file, a late catch-up and an uncommitted repository are said

The audit of the addendum "what a snapshot cannot record is said" (2026-11-01) found three more silences.

**A file git cannot read is named, even a tracked one.** The agent may
change a tracked file and then make it unreadable (`chmod 000`), which its
jail allows. `add -A --ignore-errors` then skipped the file, the index kept
its old content, and nothing said so: the review, the council and a rewind
all saw nothing. The app now reads git's complaints. `unable to index file
'X'` becomes a `NotAdded` entry for `X`, and any line the app does not
understand fails the snapshot instead of being passed over. The step is
uncertain and says why. The review and the council name the file, and a
rewind reports it in `not_seen`, because it could not see the file and
therefore left it as it was.

**The step that records late is the uncertain one.** A folder past the cap,
or a file git could not read, is recorded by a later snapshot, once it is
small enough again or readable. The step of that later snapshot took the
files as its own, or as the person's when the snapshot fell between calls.
The run now keeps what its last snapshot missed. When a later snapshot no
longer misses it, the step that names those files marks them uncertain. If
the catch-up falls between calls, those files go to a background step,
never to the person. The reasons are kept per step for the session: in
`RunTimeline::reasons`, in the `uncertain_because` field of
`step.recorded` (with `uncertain`), and in `code_timeline_list` while the
run is followed. The stored rows hold which files are uncertain, not why;
that needs no migration.

**A nested repository is named however it appears.** Git skips a
repository nested without a commit (`'X/' does not have a commit checked
out`). It also names one inside an ignored folder as `X/` in `ls-files
--others`. Both are now added to the store's nested repositories, the list
the rewind report and the review (`CodeReviewChanges.nested_repositories`)
read. The council keeps its walk through descriptors.

**Smaller points.**

- **Order of the evidence.** The council's notes, what the capture left
  out, the secret-shaped files, the repositories that appeared and the
  ignored files that changed all come before the stat and the patch. The
  60,000-character limit then cuts the patch, never these sections.
- **A file turned into a folder** between the listing and the add is named
  `NotAdded`, not dropped as gone. Only a path that no longer exists is
  dropped.
- **Ignored files listed one by one** count in the 100,000 budget. Past it,
  their folder is named.
- **The review panel** says how many entries it did not list beyond the
  first 50.

## Addendum 2026-11-01: no name is ever taken from git's error text

**The rule.** The app never takes a file name from what git prints on its
error stream. A name is the agent's to choose, and it can be made to read
like any complaint git prints. One example the audit forged: a folder named
`x'`, then a newline, then `error: 'src`, holding an unreadable file whose
name carries `' does not have a commit checked out`. That pair made the app
declare `src` a nested repository. Every file of `src` then left the step,
the step recorded them as deleted, and every restore under `src` was
refused. Git's error output now tells only THAT something went wrong, which
makes the step uncertain at the least. It never tells WHAT. The app reads
WHAT from the store's own state, in NUL-separated output, and checks every
claim on the disk (`Store::after_complaint`, `shadow_checked.rs`).

**This corrects two promises of the addendum "an unreadable file, a late catch-up and an uncommitted repository are said" (2026-11-01).**

1. *"`unable to index file 'X'` becomes a `NotAdded` entry for `X`."* That
   name came from the error text. After an add that complained, the
   tracked files that were not recorded are now the ones whose index entry
   differs from the disk (`diff-files -z --name-only`). The untracked files
   not recorded are the ones the add left behind (`ls-files -z --others
   --exclude-standard`). A file that is gone from the disk is not named.
2. *"A nested repository is named from `'X/' does not have a commit
   checked out`."* That name also came from the error text. A nested
   repository is now one of two things. It can be a folder git lists in
   NUL-separated output (`ls-files -z --others`, inside the add's own
   folder or a folder ignored since) whose `.git` entry the app sees
   through descriptors without following a link. Or it can be a gitlink
   the add made, again with its `.git` on the disk.

The same audit found two more defects, both fixed.

- **A folder that cannot be read.** Git only warns about one (`chmod 000
  src` gives exit 0). The shadow store also took such a folder for a nested
  repository: `find_nested` treated an error reading its `.git` entry as a
  `.git` entry, so its files left the step without a word. Now any output
  on git's error stream counts as a complaint. A confined walk then names
  each folder it cannot open (`confined::Root::unopenable`). The index
  entries under such a folder are put back as they were before the add, so
  its files are never recorded as deleted, and the folder is named
  `NotAdded`. `find_nested` no longer takes an unreadable folder for a
  repository.
- **What a run missed lasted only one session.** It is now kept in the
  store (`missed/<run>`, next to the frozen list) and read again when a run
  is taken up or rewound after it ended. A change recorded late after the
  run ended is therefore a background change, never the person's.

**Smaller points.**

- **The busy index** is read from the disk (`index.lock` next to the store's
  index), never from git's words. A file named `index.lock` in the folder
  no longer makes every failure look like a busy index.
- **What a rewind could not see** (`not_seen`) is left as it is and never
  also restored.
- **A catch-up that changed nothing visible** expires after two snapshots.
- **Names that are not UTF-8** travel as bytes from git's listing to
  `update-index` and to the disk; only what is shown is converted. The test
  runs on Linux only, since APFS refuses such names.
- **When git complains** and the app cannot tie the complaint to a path,
  the snapshot says so (`LeftOutWhy::Complained`).
- **`CodeTimeline`** is camelCase throughout (`Uncertainty.caughtUp`).

## Addendum 2026-11-01: a complaint is accounted for whole; what the timeline does not watch

**A folder that can be listed but not gone through.** The audit set a
folder to `0o600`, so its names can be read but none of them stat'ed, and
put an unreadable decoy file beside it. Three gaps let a change inside
that folder pass in silence:

- the confined walk opened the folder, could stat none of its entries, and
  skipped them;
- `diff-files` reported the folder's files on its error stream only;
- the `Complained` fallback was added only when nothing else was named,
  and the decoy was named.

The change was then attributed to the person once the rights came back.
Each gap is closed:

- **The walk.** A folder whose descriptor opens but in which no name can be
  looked up (`fstatat(".")` refused) counts as unreadable, like one that
  does not open (`confined::Root::unopenable`). It is named, and its index
  entries are kept as they were.
- **The listings.** Any output on the error stream of the listings read
  after a complaint (`diff-files -z`, `ls-files -z --others`) counts as an
  unexplained complaint.
- **The fallback.** The app checks whether what it named accounts for the
  whole complaint by running `add -A` again on a copy of the index, with
  everything named left out. If git still says anything, `Complained` is
  added alongside the named paths. The same holds when the walk reaches
  its cap of 200,000 entries.

**A folder that stops being a nested repository.** Its `.git` went, so its
files enter the store for the first time. They are recorded late,
attributed to a background change and uncertain, never to the person.

**A `Complained` caught up keeps its whole step uncertain.** It names no
path, so the step that follows cannot tell a file the agent changed in
that call from one the last snapshot missed. Narrowing it to some of the
step's files would mean guessing, so every file of that one step stays
uncertain. The catch-up then ends (`record` drops it), and the step after
it is not affected. A catch-up that changed nothing visible expires after
two snapshots.

**What the timeline does not watch: writes under `.git`.** The timeline
records the working folder and leaves out the repository's `.git`, with
everything under it. On a volume that ignores case, `.GIT` names the same
entry. Whatever the agent writes there is neither observed nor undone by a
rewind: hooks
(`.git/hooks/pre-commit`), configuration (`.git/config`, `include.path`,
`core.hooksPath`, `core.fsmonitor`), `info/attributes`, refs. A rewind
does not restore a hook the agent wrote. The app's own git never runs
those programs (`repo_git`), but the person's git will, the next time the
person runs it in that folder. The person has to know this. It belongs
next to the working-folder note of
[ADR-0140](0140-the-jail-writes-nothing-read-outside-it.md#what-the-person-sees)
(on its branch until it merges): a working folder the agent may write in
includes its repository's `.git`, and what is written there outlives a
rewind.

## Addendum 2026-11-02: a `.git` folder that is no repository is named; a lasting miss stays quiet

- **A `.git` folder that is no repository.** Git records nothing under a
  `.git` entry, whatever its case, wherever it sits. It does so even when
  the entry is no repository (`d/.git/x` in a new folder). What the agent
  writes there was therefore neither recorded nor named, and a rewind left
  it in place. Every snapshot now walks the folder through descriptors and
  names each such entry `InsideGit` (`Store::git_folders`). The entry is
  never read. The walk skips the rebuilt folders, the nested repositories
  and what was left out at the start, and stops at 200,000 entries. Two
  `.git` entries are not named: the person's own (when the folder is the
  top of their repository) and those of known nested repositories. Each
  `InsideGit` entry is reported by the step, the review, the council and a
  rewind (`not_seen`). This narrows the note on writes under
  `.git` without contradicting it: the content is still neither observed
  nor undone, but the folder is now said.
- **Named folders leave the listings.** Once a folder that cannot be read
  is named, the listings that follow leave it out: an ignore file for the
  walk (`ls-files --exclude-from`, `core.excludesFile` for the add run
  again), and an excluding pathspec plus its entries removed from the copy
  of the index for the tracked files. What git says about that folder is
  then nothing new. An unreadable folder that persists no longer adds an
  unexplained `Complained` at every step.
- **Only a new miss makes a step uncertain.** A path missed at this
  snapshot and already missed at the one before (a folder unreadable for
  hours) no longer makes every step uncertain. What it hides is recorded
  late when it becomes readable, and is uncertain then (the catch-up of the addendum "an unreadable file, a late
  catch-up and an uncommitted repository are said"). A miss that is new since the last snapshot still makes its
  step uncertain.

## Addendum 2026-11-02: a miss is new when what it hides changes; no name writes an ignore pattern

A security review of the addendum "a `.git` folder that is no repository is named" (2026-11-02) found three defects.

1. **"New" was decided by path alone.** A folder that stays unreadable
   while the agent writes under it (a folder in `0o300` lets an existing
   file be rewritten without the folder's own times moving) made no step
   uncertain. Freshness is now decided by what the miss hides
   (`Store::miss_print`). The app takes the stat (size, times, inode, mode)
   of the missed path, and for a folder the stat of every entry the index
   holds under it, each read without following a link or opening
   anything. A change to any of them makes the miss new again.
   - **A folder in `0o000` or `0o600`.** Superseded by the addendum of
     "rules at the cause for what a snapshot misses" (2026-11-02): see
     there for what remains true.
   - **A miss whose content cannot be told.** That covers a folder past the
     cap and an unexplained `Complained`, which stay new at every snapshot
     where they persist.
2. **The search for `.git` entries could stop in silence.** It stopped at
   the walks' cap, and its errors were dropped. It now has its own budget
   of 2,000,000 entries, since it reads only names and kinds. Past that
   budget the snapshot says it is incomplete with `OverCap` on the folder,
   and on an error with `Complained`.
3. **A name could write an ignore pattern.** Names of folders that could not
   be read went into ignore files, line by line. A folder named `x`, then a
   newline, then `*` added a `*` pattern that hid everything. No gitignore
   line can hold a control character, so a name with one is no longer
   written to any ignore file the app writes (`exclude_pattern` returns
   `None`):
   - in the listings after a complaint, the complaint then stays
     unexplained (`Complained`);
   - in the store's own exclusions, the path is recorded rather than left
     out.

   The review asked for excluding pathspecs instead of ignore files. That
   was measured and kept only for the tracked entries (`diff-files`, the
   copy of the index). For the walk of untracked files, git still opens an
   excluded folder and warns about one it cannot read. That would bring
   back a `Complained` at every step for a folder that stays unreadable
   (addendum "a `.git` folder that is no repository is named"), so the
   ignore files stay for expressible names.

## Addendum 2026-11-02: rules at the cause for what a snapshot misses

An independent audit of the addendum "a miss is new when what it hides
changes" (2026-11-02) rated it 3.5/10. Its
claim that "nothing can be written in [a folder in `0o000` or `0o600`]
without a `chmod`" was false. Writing in such a folder can go through:

- a descriptor opened before its mode changed;
- a hard link made before;
- a mapping (`mmap`) made before.

A `chmod` does move the folder's change time, but these three do not.
The rules are now these.

1. **A stable print only for a folder that cannot be gone through.** A
   folder the app has no search permission on (`0o000`, `0o600`) is the
   only miss with a print, and the print is its own stat
   (`Store::miss_print`). A file can be written in it in three ways, and
   none of them comes from a process the run does not follow:
   - with a `chmod`, which moves the print;
   - through what a process held from before (descriptors, hard links,
     mappings), and such a process is a background one;
   - from inside the agent's own call, whose window the freshness marks.

   So while a background process the run follows is alive, no miss has a
   print. A folder that can be gone through but not listed (`0o300`), a
   file, a name that is not UTF-8, a folder past the cap and an
   unexplained complaint have no print either. Each is new at every
   snapshot, and every step while it lasts is uncertain. No index read
   enters the print, so an index that cannot be read cannot make it look
   stable.
2. **Freshness is carried, never lost.** A snapshot that finds a fresh
   miss marks every call open at that moment, not only the one it ends.
   The freshness waits until a step carries it: the next step recorded,
   which is uncertain and says why. Between calls, that step is a
   background step, never the person's. A call that changes only what a
   miss hides gets a step with no file, uncertain, and the reason (the CLI
   emits it like any step).
3. **Git no longer dies on a folder it cannot go through.** Before the
   add, one confined walk (`confined::Root::survey`) finds the folders the
   app cannot open, list or go through. It also finds every `.git` entry
   (the search of the addendum "a `.git` folder that is no repository is
   named", now in the same walk) and reads names with the
   kinds `readdir` gives, without a stat per entry. The add leaves those
   folders out by an ignore file (`core.excludesFile`). If git still dies
   (exit 128), the folders are found again and the add is retried. If it
   still dies, the snapshot carries `Complained` on `.`, so every file
   observed is uncertain and every open call's step says why. The CLI
   stream carries each step with `uncertain_because` and the snapshot's
   `left_out`. The app's panel for them waits for the rail (C2.3). A
   folder past the walk's cap or deadline is `OverCap` on `.`.
4. **No name writes a pattern.** The store's lists of large files and
   nested repositories are NUL-separated (`large.lst`, `nested.lst`), and
   a name with a control character is refused on insertion. A gitignore
   line cannot hold such a name: an ignore file the app writes never
   receives it, and the add that cannot leave it out is reported as
   above.

The previous addendum also gave a wrong reason, now corrected. A name no
ignore line can hold leaves the complaint unexplained because
`complains_beyond` refuses the same name and answers that something is
unexplained. It is not because git warns about the folder.

## Addendum 2026-11-02: a hidden folder makes a step partial, never sure; git dying is proven

A security review of the addendum "rules at the cause for what a snapshot
misses" found that a hidden folder cannot have a sound print. Suppose a
file is hard-linked out of the folder before its mode changes, into a temp
folder the jail may write. A later call rewrites it through the link, with
no live process and no open descriptor, and the folder's own stat does not
move. Measured: `a_change_under_a_folder_that_stays_unreadable_makes_its_step_uncertain`
writes through such a link. `Store::miss_print` is removed, and with it the
rule that a live background process voids every print.

**Uncertain and partial are now two marks.**

- **Uncertain** (`Step::uncertain`) concerns the files a step shows: the
  step may not have made them. A miss that is new since the last snapshot
  makes uncertain every file of the calls open at that moment, as before.
  Their reasons are kept per open window (`State::fresh_windows`), so
  each window's step is uncertain and says why, even when another
  window's step has already said it.
- **Partial** (`Uncertainty::partial`, in the step's reasons) concerns what
  the step does not show. While a miss persists (a folder that cannot be
  read, a `.git` entry, a complaint git made that nothing explains), no
  step is sure: every step names what stayed hidden through it. A call
  that changes nothing visible still gets a step with no file, partial,
  that says so. Being partial does not make the step's visible files
  uncertain: they were seen and captured.
- **Rewind.** A rewind restores a partial step's visible files like any
  other, and leaves the hidden paths as they are. It names them in
  `not_seen`, as before. Once a hidden path is readable again, what it
  held is recorded late (caught up), uncertain, never the person's.

**The add leaves out by pathspec what no ignore line can hold.** A folder
that cannot be gone through, or a large file, may have a name with a
control character, which no gitignore line can hold. The add leaves such a
path out by a literal excluding pathspec (`:(exclude,literal,top)`, passed
NUL-separated through `--pathspec-from-file`). The listings after a
complaint and the check that runs the add again do the same. A large file
with such a name is therefore never hashed, and it is named `Large`.

**Git dying is proven with an injected fault.** A seam exists in tests
only: `TEST_ADD_DIES`, compiled out of every other build. It makes the
add exit with 128 without writing anything, once or every time. Three
behaviours are proven:

- a single death is retried with the folders found again, and the step is
  recorded;
- repeated deaths give a step that says `Complained` on the folder, with
  nothing recorded;
- once git works again, what it missed is recorded late, uncertain, never
  the person's.

The same seam covers the path where a folder's name can only be left out
by pathspec.

**The CLI stream carries it all.** Each `step.recorded` line carries
`uncertain`, `uncertain_because` (with `partial` when it applies) and the
snapshot's `left_out`. A step with no file is emitted like any other. A
test of `flush` checks it, and the shared contract fixture gained one case
(append only). The app's panel waits for the rail (C2.3).

## Addendum 2026-11-02: the run's guards are the first gate of the plugin's one `pre_tool_call`, and their routes are bound like a step's

The run's guards (addendum 2026-10-31, lot C1.6) were written beside the
edit veto and the checks' gate (ADR-0125 addenda), each lot with a
`pre_tool_call` of its own. Merged, the plugin registers one hook, three
gates in turn, each in a `try` of its own so one that raises never silences
the next: the guards (`guards.py`, `check_call`), then the veto, then the
checks' gate. The guards come first because they refuse a call whatever its
tool: neither a parse (`/structure/parse`) nor the person's confirmation of
a check (an `approve` directive the runtime turns into a question) is spent
on a call that will not run, the checks' gate leaves nothing pending for
it, and the guards hear every call, an edit the veto refuses included, so a
refused edit repeated is still a repetition. Each keeps its lot's failure
mode: the guards fail open (an error lets the call through, the runtime's
own guardrails remain), the veto fails open, the checks' gate fails closed
for a run of a check.

The `/guard/*` routes are served on the plugins' port, bounded like every
plugin route, and go through `may_act`: when a timeline follows the
session, only the spawn that serves that run, in its folder, is heard (a
call's check is a beginning and may take over a run whose runtime is gone;
a usage or an output report is not); when only a guard follows it (a plan
run, or a run whose timeline did not start), the run is bound by its id to
the first spawn that acts on it, with no folder to compare. Any other
runtime is answered `tracked: false` and `allow`: its calls are not this
run's.

The plugin's log said a failing service once a minute, whatever the
reason; with the guards asking first, their warning silenced the veto's
("the edit is not checked"). It is now once a minute per reason.

## Addendum 2026-11-02: a `.git` entry and a nested repository are misses; a failed snapshot is a step; the noise is bounded

The audit of the addendum "a hidden folder makes a step partial, never
sure; git dying is proven" rated it 6/10. It reproduced the following
defects; each is closed at its cause.

- **A `.git` entry left a step sure.** The addendum "a hidden folder
  makes a step partial" says no step is sure while a `.git` entry
  persists, but the code counted only paths a snapshot could not record.
  A `.git` entry that is no repository (`InsideGit`), and every nested
  repository the store knows, now count among the misses:
  - while it stands, every step is partial and names it;
  - when it appears, the steps open at that moment are uncertain;
  - when it goes, nothing is caught up, since what was in it was never
    the timeline's.
- **Twenty thousand unreadable folders blinded the timeline.** Git's
  warnings about them filled the 1 MiB ceiling on its error stream, and
  every snapshot failed. Two changes close this:
  - The walk now runs before any git that walks the folder. Its ignore
    file goes to every command of the snapshot (`Store::shadow`,
    `core.excludesFile`), the large-file listing included.
  - Git's error stream is read up to its ceiling and drained past it,
    never a reason to stop git: the app takes nothing but its being empty
    or not.

  A snapshot that fails anyway (a store git cannot use, a FIFO, a time
  limit) no longer stops the recording. It becomes a step that says
  `Complained` on the folder, with the tree left as it was, uncertain like
  any fresh miss. A missing frozen list still refuses, as before.
- **The walk dropped subtrees when descriptors ran out.** It held one
  descriptor per folder waiting its turn, and a macOS app has 256. It now
  keeps names and opens each folder again from the root, so it holds as
  many descriptors as folders are deep. An error it does not expect
  (`EMFILE` among them) cuts it, which is said. Only a name gone, turned
  into something else, or turned into a link is passed over. The limit is
  raised at start in the app (`lib.rs`) and in the CLI (`cli/mod.rs`).
- **The noise is bounded.**
  - Calls that change nothing visible while the same paths stay hidden
    are counted on one empty, partial step (`RunTimeline::repeats`), not a
    step each.
  - A step names at most fifty paths (fresh or hidden), then one entry
    says how many more (`Uncertainty::more`); the full list is the
    snapshot's `left_out`.
  - On the CLI, a step sends `left_out` only when it changed, and
    otherwise names the step that sent it (`left_out_as`).
  - The lookups in `record` use sets.
  - Measured with folders in `0o000`, before (audit) and after (see the
    FORK_NOTES of this pass for the figures).
- **The CLI's `left_out` belongs to each step.** It is what the snapshot
  behind that step left out, kept when the step is recorded. It is no
  longer the last snapshot's at flush time.
- **The freshness survives.** A fresh miss no step carried yet is kept in
  the store with what the run missed (`missed/<run>`), so after a restart
  the next step still carries it, uncertain. Any step carries what is
  pending, a call's included. The reasons kept per window go with the
  window, and only open calls keep any.
- **A limit of git, stated (F6).** Git's index compares a file's times at
  the second unless built with `USE_NSEC`. A rewrite of the same size,
  inside the same second as the previous add, made between the add's
  `lstat` and its writing of the index, with its modification time put
  back, can be missed by that add. The next add whose stat differs records
  it, uncertain if a miss was fresh meanwhile and otherwise attributed to
  that later step. Closing this would mean refreshing the whole index with
  a forced rehash at every step (the cost of a first snapshot each time),
  so it is documented rather than closed.

## Addendum 2026-11-02: a rewind stands on a fresh snapshot and compares before it writes

The audit of the addendum "a `.git` entry and a nested repository are
misses; a failed snapshot is a step; the noise is bounded" rated it 5/10
for one destructive regression. A snapshot that failed returned the last
tree with `Complained` on the folder. A rewind then diffed its target
against that stale tree, and since a rewind leaves `Complained` paths
alone only when they are named, a file written during the failure was
deleted. Two independent rules now govern every rewind, and each is
tested on its own (with the other switched off).

**Rule 1: a rewind needs a strict, fresh snapshot.** A rewind first takes
a snapshot of the folder as it is. If that snapshot fails, the rewind is
refused (`code_timeline_unseen`) and touches nothing. A failed snapshot
has its own reason, `Failed`, which means "nothing was seen". It is never
confused with `Complained`, which means "git skipped something it did not
name". `Failed` counts among the misses like any unrecorded path.

**Rule 2: compare before writing.** A rewind overwrites, deletes or
recreates a file only if its content on the disk now is identical to the
version the store has of it in that fresh snapshot. The file is read
through descriptors from the folder's root, without following a link, and
hashed as git hashes a blob (a link compares its target, a missing file
compares as missing). Anything else (different content, unreadable, larger
than what is compared, another kind of entry) is left as it is and named
in the report as changed since, not touched (`changed_since`). This rule
holds even when a snapshot is wrong (blind, racy): it is the defence that
depends on nothing else.

The other findings of the audit:

- **One deadline, readers never wait.**
  - A snapshot has one deadline for all its gits: each gets what is left
    of it (`run_within`), and past it the snapshot fails (`Failed` for
    the step).
  - Readers (`steps`, `reasons`, `left_out`, `repeats`, `drain`,
    `strategy_for`) read a published view under its own lock, held only
    to copy, never while git runs.
  - The writers still take the snapshot in order under the state lock
    (two beginnings must not compare their trees out of order), so the
    snapshot runs outside any lock a reader takes.
  - `code_timeline_list` reads off the async runtime.
  - Past 256 folders that cannot be read, they are left out by their
    deepest common folder that brings them under the cap. The group is
    named `NotAdded`, its earlier version kept, never deeper than the
    first level. Each git is no longer given twenty thousand patterns.
- **The walk.** A name read as a folder that is then gone, or a link,
  when it is opened again cuts the walk (`cut`, said as `OverCap`). It is
  never passed over in silence.
- **Repeats.**
  - A call is counted on the last empty, partial step only when no fresh
    miss is pending.
  - The count is kept in the store with what the run missed.
  - The CLI sends the step's event again, same `step_id`, with `repeats`
    (an optional field added within schema 1) each time it grows.
- **Bounded events.** A CLI event names at most fifty paths of what a
  snapshot left out, then one entry with its own reason, `more`, saying
  how many more.
- **Git's streams.** When git exits, its process group is killed. Its
  output and error streams are read with the snapshot's deadline, so a
  grandchild that keeps a stream open blocks nothing.
- **The ignore file.** Each snapshot writes its own ignore file and gives
  it only to its own gits, through a scope on its own thread and for its
  own store. Clones of a store never share it.
- **Limits, stated.**
  - Grouping cannot gather folders that sit at the top of the folder.
    Twenty thousand of them still cost a snapshot about 11 s, measured.
    That is within the deadline, and no reader waits on it. Feeding the
    index from the walk's own list (`update-index --stdin`) would remove
    this cost. It was not done in this pass.
  - The comparison costs 0.63 s on a rewind of 1,000 files. The rest of
    such a rewind is dominated by the existing restore, which reads each
    blob with a git process of its own.

## Addendum 2026-11-02: a rewind never destroys what the store does not have; the index is fed by the walk

The audit of the addendum "a rewind stands on a fresh snapshot and
compares before it writes" rated it 6/10. It found two high defects:

- **A write during a rewind was overwritten, unnamed.** Every file was
  compared first, then written one `git cat-file` at a time, so the k-th
  file waited about k × 45 ms.
- **Grouping hid readable siblings.** 257 `chmod 000` under `src/` made all
  of `src/` irreversible.

Both are closed at their cause by a change of structure.

### The rewind's three rules

Each rule is written as an invariant and tested alone, the other barriers
switched off by a test flag.

1. **A fresh, strict snapshot.** The rewind takes its own snapshot and
   reads that snapshot's result. On an error it is refused
   (`code_timeline_unseen`) and touches nothing. No label decides this:
   `Failed` in `left_out` is a separate barrier (`not_seen`), so one wrong
   label can no longer bring down two barriers.
2. **Compare at the moment of writing.** Each file is written beside its
   name, then exchanged with what stands there in one step:
   `renameatx_np(RENAME_SWAP)` on macOS and iOS,
   `renameat2(RENAME_EXCHANGE)` on Linux. Elsewhere the entry is first
   moved aside, then the new one moved in, which is the stated limit there.
   On Windows, the entry is read, then replaced. What was set aside is then
   read through the folder's descriptor and compared with the store's
   version of it in the fresh snapshot. If it is anything else, it is
   exchanged back and named `changed_since`. If a write landed on the new
   file meanwhile, that write is the newest and goes back in place.
3. **Keep before destroying.** Whatever the rewind sets aside that the
   store does not already have is written into the store (`hash-object -w`)
   before it can be removed. It is pinned with the rewind
   (`runs/<run>/kept-<step>`) and named in `kept_in_store`. Nothing that
   cannot be read whole (a folder, a fifo, past 256 MiB) is ever removed: it
   goes back. A removal moves the entry aside the same way, so a rewind
   destroys no content the store does not have.

Nothing set aside is removed at once. Every such entry is read again once
every file is written (`Aside::settle`), and removed only if it is
unchanged. A write that reached it meanwhile is kept, put back in place as
the newest, and named. This catches an `open` the exchange overtook: the
old file was found, then truncated and written once it was set aside. A
property test found that case 2 times in 500 before the settle; since then
it finds none.

The limit, stated: a process that holds the old file open and writes into
it after it was settled writes into an inode no longer at the name. What it
held until then is kept; what it writes later is out of reach.

The blobs a rewind writes are read by one `git cat-file --batch` (per
256 MiB), under the store's Seatbelt profile like every git of the store.
The rewind is a step of its own, built from its own list of writes, never
from a snapshot taken after them. So a snapshot that fails then changes
nothing (the audit's I), and a rewind is undone by another. A change of
case alone, on a file system that ignores case, is one file: written where
it stands, then renamed.

Measured on a loaded machine (load average 8 to 10), a rewind of 1,000
files takes 2.0 s and runs 32 gits. The audit measured 45.6 s and 1,000
gits. The rewind still holds the run's state from its snapshot to its step,
about 2 s here: a beginning or an end waits that long, by design, since
they must not compare trees out of order.

### The index fed by the walk

Git no longer walks the folder for a snapshot:

- The app walks it once (`Root::survey`, through descriptors), and gives
  `update-index --add --remove --replace -z --stdin` every file it met
  that the index tracks or that no rule ignores.
- What the rules ignore is decided by `git check-ignore` over that same
  list, the store's own rules included. The frozen exclusion list alone was
  not chosen: it holds only what was ignored at the start, and it would
  drop the person's rules for files created since. A file ignored since the
  start is recorded when the rules are frozen.
- An entry the walk did not meet leaves the index.
- A folder that cannot be read is never gone into and never grouped. What
  it held keeps its last recorded version, and it is named on its own; the
  steps show at most 50 names, then "and N more".
- Readable siblings are always recorded and reversible.
- No ignore pattern is ever written for a folder, so twenty thousand of
  them cost git nothing.

Measured (`measure_a_snapshot_with_locked_folders`):

| Locked folders | Before | After, per snapshot |
|---|---|---|
| 20,000 under `src/` | 14.0 s | 1.3 s |
| 40,000 at the top | 11.7 s per git (snapshot `Failed`) | 2.5 s |

**A walk past 400,000 entries fails the snapshot.** The same holds for a
walk past its deadline, or one something moved under. The review is
then blocked and the rewind refused. That is safe, and it is a cheap
block for an agent: a loop of `mkdir` is enough. It is visible as a step
that says `Failed`, and as the rewind's refusal.

### The snapshot's deadline

The deadline starts before the store's guard is waited for. The wait is
bounded by it, and past it the snapshot is `Failed`. The daily `gc`
prunes nothing younger than a week, so it runs without the guard. The
prune of everything unpinned (`now`, only on a store no process follows)
holds the guard, and a snapshot waits for it within its deadline. The
code service asks whether a run is idle off the async runtime.

### Smaller points

- `not_seen` takes every path the fresh snapshot named (`Large`, `Whole`,
  `NotAdded` and the rest), not only what a later snapshot may record.
- The flaky layout test picks fan-out names no object has.
- The gate's mutations run on a copy of the worktree, never on the
  worktree itself.

## Addendum 2026-11-03: everything the walk saw is in the tree or named; a rewind that stops is finished or undone

The audit of the addendum "a rewind never destroys what the store does not
have" rated it 6.5/10. It found no loss of content on macOS. One defect
alone kept the P1 gate shut: `update-index` drops a path under a name git
takes for `.git` (`GIT~1`, `.git.`, `.git `, `.g` + U+200C + `it`) with a
word on its error stream and exit 0. A file there was neither recorded nor
named, and the step said it was sure.

### Invariant: everything the walk saw is in the step's tree, or named

It is checked, never assumed. After every `update-index`, the index is read
back in one listing, and any path the walk gave that is not in it becomes
`NotAdded`, with its name. This is the one guard that holds whatever git's
rule. It costs 0.09 s of `ls-files` and a set check of about 0.14 s on
400,000 entries.

Two more guards stand beside it:

- The walk applies git's own rule (`verify_path`, with `is_hfs_dotgit` and
  `is_ntfs_dotgit`, git 2.50). Every component git refuses is a `.git`
  entry: never gone into, named `InsideGit`, the step partial. That covers
  every case of `.git`, trailing dots and spaces, `GIT~1`, streams after
  `:`, and the 16 code points HFS+ ignores. The list is in `code::git_names`.
- A word on git's error stream after an `update-index` that succeeded makes
  the step uncertain (`Complained` on the folder). Its text is never read.

A property test of 200 folder names drawn from these rules and from noise
finds every file in the tree or named.

### Partial is not uncertain

A fresh miss, such as a folder that cannot be read, means content the step
did not see. The step is partial and names it. It is no longer uncertain:
the attribution of what was seen does not change.

Uncertain is kept for a doubt about who wrote what was seen:

- a window closed without its end;
- calls that overlapped;
- a background process;
- something recorded late;
- git saying something nothing named explains.

This overrides one point of the 21st pass, "a fresh miss makes the steps
open at that moment uncertain", in favour of the reversibility of what was
seen. A `mkdir && chmod 000` at every call no longer stops the default
rewind from putting back what the calls wrote.

### Invariant: a rewind that stops is finished or undone, never the person's

A rewind can stop on an error or because the process is killed. Either
way, it is finished or undone at the next opening of the run, and its
writes are never attributed to the person.

- **Before the first exchange**, the rewind journals what it will do in
  the store (`rewinds/<run>-<id>.json`, synced, the file and its folder):
  - each name, and where it is written;
  - the temporary name it will set what stands there aside under (chosen
    now and passed to `replace`);
  - the blob the store expects there, and the blob the rewind puts there;
  - the run, and the step it returns to.

  The tree it means to leave is pinned (`rewinding/<id>`).
- **What it keeps is pinned at once**, by a ref of its own per content
  (`kept/<seconds>-<uuid>`, a one-entry tree that says where it belongs).
- **An error after its first write** returns a partial report
  (`interrupted`: what was written, kept and refused), never a bare error. A
  marker in the run's state records the writes as a `Rewind` step at the
  next snapshot.
- **At the opening of a run, before any snapshot**, a journal left
  unfinished is replayed:
  - a temporary at the expected version, or at the rewind's own, goes;
  - one holding anything else goes back to its name if the name is free;
    else it is kept in the store, pinned, and named (`SetAside`);
  - the stopped rewind's writes are recorded as a `Rewind` step.
- **No snapshot ever takes a temporary for the person's file.** The walk
  leaves `.<name>.subrosa-<32 hex>` out and names it (`SetAside`).

A property test stops a rewind at each of its stop points in turn (a panic,
as a killed process), then opens the run again. At every point:

- the person's uncaptured version is still at its name;
- every later step but the person's own is a `Rewind`;
- no temporary is left unnamed;
- a new rewind completes the return.

### Order

Removals go first, the deepest first, and are settled, so the folders they
empty are gone. Writes come after. A write a folder still blocks is tried
once more, then refused with its reason (`refused_reasons`:
`folder_in_the_way`, `link_on_the_way`, `nested_repository`), never named
`changed_since`.

### Volumes without an exchange

The rewind tries `RENAME_SWAP` once on two temporaries of the folder's
volume. Where it is refused (exFAT, FAT, SMB, some NFS mounts), the whole
rewind is refused before anything is written
(`code_timeline_no_exchange`).

Where a rename that never replaces is refused midway, what was set aside
goes back by a plain rename once its name is seen free. Otherwise it stays
set aside, to settle, and the report says so.

### Windows

Without descriptors or an exchange, the entry at the name is first moved to
its quarantine name by `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING`, a
move that never replaces. It is read and judged there, and the new entry is
moved in the same way.

- A write that lands at the name in between keeps its place: the move in
  fails and nothing is replaced. What was quarantined goes back, or stays
  to be settled.
- `ReplaceFileW` was not chosen: it merges attributes and may replace what
  was written in between.
- The report says `without_exchange`.
- The path was compiled for `x86_64-pc-windows-msvc` in a crate of its own
  holding the confined layer. The whole app cannot be checked for Windows
  here, and nothing ran on Windows.

### Kept versions

`subrosa-code timeline kept <run>` lists them and `timeline restore-kept
<run> --kept <id>` puts one back. The desktop command
`code_timeline_restore_kept` does the same; its surface comes with the
timeline panel (lot C2.3). A kept version goes back by the same confined
way: exchanged with what stands there, which is itself kept aside first.

The pins live under `kept/`, outside `runs/<run>/`, which maintenance
removes to keep the stores within their size. Each has a name of its own,
never reused. They stay for 30 days (`KEPT_FOR`), then maintenance unpins
them and a later `gc` may drop the content.

### The walk keeps a descriptor per folder on its way

One `openat` per folder, from its parent: no folder is opened again from
the root. The walk goes at most 256 folders deep (`MAX_DEPTH`). A folder
deeper is left out and named `NotAdded`, and the snapshot is taken all the
same.

| Depth | Before | After |
|---|---|---|
| 250 | 0.68 s | 0.02 s |
| 1,000 | 36 s | 0.01 s, the rest named |
| 2,000 | cut at 300 s | 0.01 s, the rest named |

Step 0 publishes what it could not record.

A rewind of 1,000 files now takes 1.7 s with 39 gits.

## Addendum 2026-11-03: decide on an identity or a recorded fact, never on the shape of a name

The audit of the addendum "everything the walk saw is in the tree or named"
rated it 6.5/10. Three of its four blocking defects came from one cause: a
decision taken on what a name looks like. Each is now taken on what a thing
**is** (its device and inode) or on what was **recorded** (the journal).

- **The person's git folder is known by its identity (A).** At the top of
  their repository, a `.git` entry is exempt only if it is spelled `.git`
  exactly and is the same file (device and inode) as the repository's git
  folder, or a plain `gitdir:` file that leads to it. A link never is.
  `GIT~1`, `.git.` or `.git ` beside the true `.git` is named
  `InsideGit`, and the step is partial. In a nested repository only its
  own `.git` is exempt. A folder is taken for a nested repository by a
  `.git` spelled so, nothing else.
- **A stopped rewind owns only what its journal proves (C).** Its step
  holds only the names its journal lists whose content in the new tree
  is the blob the rewind put there, or nothing for a removal. Anything else,
  such as the person's edit while the app was closed, is attributed as
  usual, and a later rewind keeps it as theirs.
- **A temporary is one a journal lists (S1).** The walk leaves out only
  the temporaries an unfinished journal of the folder lists, by their path.
  Any other name of the shape `.<name>.subrosa-<32 hex>` is an ordinary file
  or folder: recorded, and reversible.

  The one exception: a journal that cannot be read. Its temporaries are
  then left out by their shape and named, the folder is named, and the
  folder's rewind is refused (`code_timeline_journal_unreadable`, the
  journal's place in the details) until the person decides.
- **The walk stops where git cannot record, not at a depth (D).** Git runs
  in the folder and `lstat`s the relative path, which the system refuses
  past `PATH_MAX`. Measured on macOS: 1,023 bytes accepted, 1,025 refused,
  and git then fails the whole add. A path past `MAX_PATH` is never given
  to git, and is named `NotAdded`; the step is partial. A folder no file of
  which could fit is not gone into. A safety bound of 4,096 folders guards
  the descriptors the walk keeps. Everything recorded, however deep, is put
  back by a rewind, through descriptors.

  Measured walks:

  | Chain depth | Walk |
  |---|---|
  | 300 | 0.03 s, everything recorded |
  | 1,000 | 0.08 s, cut at about 510 levels, past git's length, named |
  | 2,000 | 0.08 s, cut at about 510 levels, past git's length, named |
- **Journals are settled by folder, not by run (J).** Every opening of a
  run, and every snapshot of the folder, first settles the temporaries of
  any unfinished journal of the folder, whatever run wrote it, except one
  being rewound now. The journal stays until its run records its writes,
  attributed to that run by its step.
- **Restoring a kept version keeps modes and the rewind's checks
  (K1, K2).** What stands at the name is kept aside with its execute bit
  (`100755`). The live command goes through the run's state: it is refused
  while a call is open, and refused inside a nested repository.

## Addendum 2026-11-03: the person's git folder is an identity taken once, and what git runs is watched

The audit of the addendum "decide on an identity or a recorded fact" rated
it 7/10, and kept the P1 gate shut for one defect: the identity of the
person's `.git` was read again **through the path `.git`** at every
snapshot. The comparison was circular. An agent that ran
`mv .git .git-real && mkdir .git` made its own folder "the repository":
its content was neither recorded nor named, the step was sure, and a
rewind took 27 files out of the moved repository.

- **The identity is taken once (G1).** The device and inode of the
  repository's `.git` entry, and of the git folder it is or leads to, are
  read when the store is opened for a run, and kept with the run's frozen
  rules (`g` line of the frozen record). A run taken up again, or rewound
  by another process, takes them from there (`Store::for_run`), never from
  the path.
- **It is known wherever it stands.** The walk compares the inode `readdir`
  gives, and checks it with `fstatat`. An entry git takes for `.git` is
  always checked, and a folder is checked again on the descriptor it opens.
  The person's folder, under any name, is never recorded and never gone
  into (`Survey::own_git`). When it is not at its place, it is named
  `GitMoved` where it stands, or at `.git` when the walk did not meet it
  (replaced by a copy, moved out of sight). The step is partial for as long
  as it lasts.
- **Any other `.git` is `InsideGit`.** On unix, no entry is exempt by its
  name any more. A `.git` the agent made, or a copy of the real one (another
  inode), is named, and the step is partial.
- **A rewind refuses, and never writes through it.** While the person's
  folder is away from its place, the rewind is refused
  (`code_timeline_git_moved`), naming where it is and asking the person to
  move it back. Every write of a rewind, of `restore-kept` and of the
  review's revert goes through a root fenced by that identity
  (`Root::fenced`). A folder on the way, or the entry itself, that is the
  person's git folder is refused (`Refusal::RepositoryGit`), checked on the
  descriptor opened, so a move between the check and the write is refused
  too.
- **A stopped rewind's step holds only what it proves (C2).** Its tree is
  the tree before it plus the entries its journal proves
  (`Store::tree_with_many`). The steps after it start from that tree. Their
  diffs no longer show the person's edit in the rewind's step, and a rewind
  **to** that step no longer brings the person's later edit back.
- **What git runs is printed at every snapshot (G2).** The print covers:
  - `hooks/`, `info/`, `config`, `config.worktree` and `commondir`;
  - in the git folder, in its common folder, and in each known nested
    repository's `.git`.

  For each entry it records the kind, size, inode, change time and modified
  time, from `lstat` alone; the change time is set only by the kernel.
  - **A change** makes the steps open at that snapshot uncertain, not
    partial, and names the path (`GitChanged`), even when nothing else
    changed. It is a fact of that moment: the next print is compared with
    this one. A git folder that appears (a nested repository found since)
    or goes is named once, by itself, never once per hook it holds.
  - **The print persists** with the run's missed record, so a run taken up
    again still sees a change.
  - **Past 2,000 entries**, the folder is printed as changed at every
    snapshot, so a hook cannot be hidden behind many files.

  Measured cost on this repository (a linked worktree: its git folder and the common folder, 22 entries): 0.18 ms per print, against a snapshot of tens of milliseconds.
- **A journal that cannot be read says what to do (JU).** The refusal names
  the journal's path and tells the person how to recover. They keep or
  delete the files it set aside, which are named
  `.<name>.subrosa-<letters>`, then set the record aside. The sentence goes
  through `tr!` in six languages.

  Setting the record aside moves it to `rewinds/set-aside/` in the store,
  kept but never read again. The files it set aside then become ordinary
  files of the folder, which the next snapshot records. It is available as
  `subrosa-code timeline set-aside-journal <run>` and as the desktop-only
  command `code_timeline_set_aside_journal`, which has no surface until the
  timeline panel (lot C2.3).

Limits:
- Without descriptors (Windows), the identity is not read, and the `.git`
  at the top of the repository stays exempt by its name, as before.
- The fence protects the person's git folder by its identity, not a copy of
  it.
- A person who replaces their own `.git` during a run sees every later step
  partial, and the rewind refused, until they start a new run.

## Addendum 2026-11-04: an identity kept by folder, for every git folder, never taken again in silence

The audit of the addendum "the person's git folder is an identity taken
once" rated it 7.5/10. The P1 gate stayed shut, narrowly, on two defects
with one cause: the identity was kept in the wrong place.
- **V2.** A run with no frozen identity, or a new run opened after a move,
  read the identity through `.git`. A valid fake (`git init`) was then
  taken for the person's repository.
- **W2.** A nested repository's `.git` had no identity at all, so a rewind
  with the uncertain changes took it apart.

- **Kept by folder (V2).**
  - The store keeps the identities of the folder's git folders in
    `git-identities`. They are read once, the first time the app sees the
    folder: the store is made then. They are never read again through a
    path the agent can point elsewhere.
  - Every run of the folder uses them, old or new. A run that froze one
    (pass 27) gives it to a folder that has none. A folder that has one
    keeps its own.
- **Unverified, never taken in silence.** A store an earlier version made,
  with no identity kept and none frozen by its run, is unverified:
  - `.git` is named (`GitUnverified`) and every step is partial;
  - the rewind is refused (`code_timeline_git_unverified`), and the message
    says to confirm.

  The person confirms once: `subrosa-code timeline confirm-git <run>`, or
  the desktop-only command `code_timeline_confirm_git`, which has no
  surface until lot C2.3. Confirming reads the repository at `.git` now,
  and each nested repository's `.git`, and keeps them for the folder. It is
  the only way an identity changes.

  The same applies when the kept identity is no longer at `.git` (moved, or
  replaced by a valid fake). `GitMoved` is named and the rewind refused
  (`code_timeline_git_moved`, which names the places), until the folder is
  put back or the person confirms the repository as it stands.
- **Nested repositories have their own (W2).** A nested repository's `.git`
  identity is read when the walk first finds the repository, and kept by
  folder. The walk knows it wherever it stands, under the rules of the
  person's own:
  - **moved** within its folder (`vendor/lib/.gitx`): it is `GitMoved`,
    never recorded, and every rewind is refused (`include_uncertain`
    included);
  - **renamed whole** (`vendor/lib` to `vendor/lib2`): it is still a
    repository, its files never enter a tree, and its new name is kept;
  - **gone** with its folder: its identity goes too;
  - **writes**: the fence holds every identity the store keeps.

  The person's `.git` moved into a folder that git tracks is named there,
  never taken for a nested repository.
- **The print follows every git folder git resolves (W3, W6).** It covers:
  - the git folder and its common folder;
  - each nested repository's `.git` folder;
  - the folder a nested `gitdir:` file leads to, while it stays in the
    repository or the folder (the file itself is printed too);
  - under each of them, `modules/` (a folder holding `HEAD` is a
    submodule's git folder, at any depth, up to 16) and `worktrees/*`.

  In each it prints `hooks/`, `info/`, `config`, `config.worktree`,
  `commondir` and `objects/info/` (`alternates`). No git is run for it: a
  nested repository is the agent's to configure, so the app reads its
  `gitdir:` itself rather than running `git rev-parse` in it. Measured on
  this repository, whose common folder holds the other worktrees: 53
  entries in 0.83 ms per print.
- **One reason per git folder (N).** A change is one `GitChanged` reason per
  git folder changed, named by that folder. The changed paths, at most 50
  of each, are in the step's left-out list. A print past its cap is one
  reason, not fifty.
- **One writer (JS).** The timeline opens the folder for writing only
  through `Store::fenced_root`; every other opening is a `ReadRoot`, which
  has no method that writes. A test fails if any other `Root::open` appears
  in `timeline/`.

  `settle` now goes through the fence. A temporary whose way goes through a
  known git folder is left in place and named.

## Addendum 2026-11-04: proofs before a git folder is believed, and a print that counts

The audit of the addendum "an identity kept by folder" rated it 7/10. The
P1 gate stayed shut on three local defects and one remaining case of V2.

- **Never "verified" without an identity (V2).** `GitKnown` holds exactly
  one of three things. Every way of opening a store ends in
  `GitKnown::checked`, and each branch is tested.
  - **An identity**: the person's git folder is known.
  - **The recorded fact of no repository**: the folder was in none when the
    app first saw it, or when the person confirmed it.
  - **Unverified**: everything else. That covers a store an earlier version
    made, whatever `.git` holds now (valid, invalid or gone), an unreadable
    record, a record with nothing about the top, and a first sight whose
    `.git` cannot be read.
- **A nested repository's identity follows a new path only on a proved
  rename (A1c).**
  - The store also keeps the nested repository's folder identity.
  - A `.git` met in another folder is the repository's rename only when the
    old folder is gone **and** the folder it is in now IS the repository's
    folder (same device and inode). The second condition implies the first
    on any file system without hard-linked folders; it stays as a guard.
  - Anything else is `GitMoved`, and the identity is never adopted for the
    new path.
  - A nested repository that holds the rewind stays opaque while its `.git`
    is away. Its folder is not walked into, so the person's files in it are
    never taken for the call's, and a rewind cannot remove them.
  - A store that kept a nested identity without its folder (pass 28) reads
    the folder while the `.git` is at its place.
- **Only the repositories that predate the run, or were confirmed, hold its
  rewind (DoS).** The run freezes, when it opens, the `.git` entries of
  the nested repositories known then (`p` and `n` lines of its frozen
  record; a record without them means every one holds).
  - A repository the agent made during the run, whose `.git` moves, is
    named `GitMovedNew`. It is never recorded and never removed, and it does
    not refuse the rewind of the rest.
  - Its folder is let go rather than kept opaque: what is in it is recorded,
    late and uncertain, so nothing can be hidden behind a `git init` and an
    `rm`.
  - The refusal for a repository that holds the rewind asks the person to
    check that each `.git` there is theirs before confirming.
- **The print counts every read, and stops at the snapshot's deadline
  (B, N).**
  - Every entry listed, every folder opened (`modules/`, `worktrees/`,
    `objects/`) and every git folder printed counts in the same budget of
    2,000. The snapshot's deadline is the printer's.
  - Past either, the reading stops. The comparison then gives one reason
    only, `GitPrintCut`: uncertain, named by the git folder being read.
  - The comparison finds each label's git folder by its prefixes, never by
    scanning every git folder, so it is linear (10,000 new git folders
    compared in well under a second; the scan took minutes).

  Measured on the scratch volume:

  | Case | Call end | `observe` |
  |---|---|---|
  | 20,000 `worktrees/w*/worktrees/z` (138 s before) | 0.34 s, cut | 0.22 s |
  | 20,000 `modules/m*/x/y` without `HEAD` (1.96 s before) | 0.41 s, cut | 0.23 s |

  This repository prints 57 entries in about 1 ms.
- Shape recognition of a git folder under any name, which the audit
  proposed for V2, is not done: it would decide on the shape of a name. An
  unverified folder refuses the rewind instead, until the person confirms.

## Addendum 2026-11-05: a repository the run made is the run's work, and what git executes is read apart

The audit of the addendum "proofs before a git folder is believed" rated
it 8/10. It found no loss and no "sure" step that lies, but the P1 gate
stayed shut in the strict sense on three points.
- **D1, D2.** A repository the agent made was opaque and fenced, so what
  the run wrote in it, or in its moved `.git`, could not be undone.
- **D3.** A print cut on purpose hid which hook changed.
- **D4.** A nested repository's folder lost its opacity once renamed and
  emptied of its `.git`.

- **Only the person's repositories are opaque and fenced (D1, D2).** The
  person's repositories are the ones the run froze when it opened (its
  `p`/`n` lines), or the ones the person confirmed.
  - The store opened for a run carries that set (`Store::for_run`). The
    walk's identities, the fence, the nested repositories the walk leaves
    out, and the check of a `.git` on the way to a write are all limited to
    those repositories (`Store::holds_nested`, `GitKnown::marks`).
  - A repository found since is the run's work. Its files are recorded and a
    rewind takes them away, like the rest. Its moved `.git` is an ordinary
    folder, recorded and undone.
  - A `.git` that stays at its place is named `InsideGit`, and the step is
    partial. Git itself cannot record a path through `.git` (`verify_path`,
    since the audit of the 18th pass), so its content remains after a
    rewind. Nothing in it runs for the person unless they work inside that
    folder, and the step says so.
  - The check of a `.git` on the way to a write is now an identity, never a
    name. A store opened for no run (the review's revert) keeps every known
    repository opaque, as before.
  - The fence of the person's repositories is whole: their `.git` entries
    and their folders.
- **What git executes is read apart (D3).** In every git folder git resolves
  for the folder, the printer first reads, within its own budget of 1,000
  entries (`EXEC_CAP`), never cut, the following: `hooks/`, `config`,
  `config.worktree` and `commondir`.
  - Only `info/`, `objects/info/`, `modules/` and `worktrees/` share the
    cuttable budget and the deadline.
  - When a print is cut, the comparison still names what git executes and
    changed: `GitChanged`, beside the single `GitPrintCut`.
  - Past its own budget (thousands of hooks), `<git folder>/hooks/` is
    named as changed at every snapshot, so the step is uncertain.
- **Opacity follows the folder's inode (D4).** The identities of a
  repository the person owns include its folder.
  - Met under another name, that folder IS the repository: it is not walked
    into, its new name is kept, and it stays opaque whatever became of its
    `.git`.
  - Its files are never the call's. The `.git` moved elsewhere is
    `GitMoved`, and the rewind refused.

## Addendum 2026-11-05: what a rewind can give back of a repository

The audit of the addendum "a repository the run made is the run's work"
rated it 7.5/10. No loss was caused by a rewind, but nested repositories
still held irreversible changes:
- **E5.** A nested repository of the person's deleted by the agent was
  lost: nothing of it was ever recorded.
- **E4.** One renamed was neither moved back nor named.
- **E1.** The `.git` of a repository the run made stayed after a rewind.
- **A2.** The fence let any unknown `.git` through.
- **H.** A comparison with one cut side could say nothing.

- **A nested repository of the person's has its own record (E5).** At
  every snapshot of a run, its working tree is recorded apart, by the
  same walk and the same add as a snapshot. Its `.git` is never recorded,
  and neither is what the fence holds (`Store::archive_nested`).
  - The record is an index and a tree of its own, built with the store's
    objects and pinned per step (`nested/<run>/<key>/<n>`) when it
    changes. It is never part of the folder's steps, so the repository
    stays opaque to them.
  - A record is taken again only when what `lstat` says of its files
    changed.
  - Its disappearance is named `GitGone`, and the step is uncertain. Its
    identity is kept until the person confirms.
  - A rewind gives back, from the record at the step, every file that is
    **missing**, through the fence (its `.git` still held). It never
    writes over what stands: the timeline does not attribute changes inside
    a repository of the person's (their history, not the run's). This is
    narrower than the three rules applied in full, on purpose.
  - It never makes a `.git` again. It says so (`nested_git_missing`), and
    the next snapshot names the repository whose `.git` is away.
  - At most 16 nested repositories are recorded at each snapshot
    (`NESTED_KEPT_CAP`). Past that, the others are named `NestedNotKept`
    and the step is uncertain.

  Measured cost of a call's end (20 files per repository, records unchanged
  after the first):

  | Nested repositories | First call | Next call |
  |---|---|---|
  | 1 | 0.40 s | 0.43 s |
  | 10 | 1.65 s | 1.14 s |
  | 50 (16 recorded) | 1.88 s | 1.36 s |
- **A repository renamed is put back (E4, E6, R).** Its folder is known by
  its inode. Met under another name, it stays opaque, is named `GitMoved`
  there, and its name is never taken from where the agent put it.
  - When it is whole (the `.git` inside still the one kept), the rewind
    moves it back to its name with `Root::move_entry`. That is a rename
    with no replace, through the fence, the folder itself being the one
    exception.
  - When its name is taken, the rewind is refused, named.
  - When its `.git` is no longer the one kept (R), there is no rename: it
    is `GitMoved` and the rewind is refused.
  - `confirm-git` keeps a nested repository known while its name still
    holds a folder (E6). One moved away stays named, and an impostor at
    its name is not taken for it.
- **A `.git` of the run's is proved, archived and taken away (E1).** A
  `.git` entry is the run's only when an earlier snapshot of the same run
  met no entry at that path, and read in full the nearest folder above it
  that it met (`RunGits::proves_absent`). This holds whether it was found
  by the walk or through the index. Anything else is the person's.
  - A proved `.git` is archived in the store when it changes
    (`run-git/<run>/<key>`).
  - A rewind to a step before it appeared takes it away file by file.
    Each file is removed only while it is still its archived content,
    compared in the exchange. The folders it empties go, and it is named
    `removed_git`. What was written into it since stays, named
    `git_left`.
  - The run's proofs are kept with its record across a restart.
  - Note: proved means created during the run, by whoever. A `.git` the
    person made between two calls is taken away too, and kept in the
    store.
- **The fence refuses by default (A2).** A write goes under a `.git` only
  when that `.git` is proved the run's, by its identity. An unknown `.git`,
  or one whose identity cannot be read, is refused.
  - A repository found during the run without a proof is the person's:
    opaque and fenced. That covers one hidden at the opening (a folder it
    could not read), skipped, or past the length.
  - A known repository holds the rewind unless it is proved the run's.
- **What git executes is compared in every git folder, and a cut is never
  silent (H).** The budget of what git executes (1,000 entries) now covers
  every submodule and worktree, with the listings that reach them, and
  `info/attributes`.
  - A comparison where either side is cut always says so (`GitPrintCut`).
  - What git executes is still compared in full and named.

## Addendum 2026-11-05: a nested repository is a folder of files, and only its `.git` is opaque

The audit of the addendum "what a rewind can give back of a repository"
rated it 7.5/10. E1, E4, E5, A2 and H held, but three defects remained:
- **Gap 1.** The separate record of nested repositories did not follow the
  three rules of the folder (attribution, rewind, post-condition), it kept
  at most 16 of them, and the 17th was only named.
- **R1.** A `.git` was "the run's" from an absence the walk could not
  prove: one moved out of a skipped folder, or one whose name is not UTF-8,
  was taken for the run's and removed.
- **Gap 2.** A `.git` the person made between two calls was taken away by a
  rewind.

It also measured 1.66 s and 74 git commands per call with 10 nested
repositories.

- **One store, one rule (the architecture).** The question was whether the
  store's own `update-index` takes the files of a nested repository as
  ordinary files. With its own `GIT_DIR`, `GIT_WORK_TREE` and index (git
  2.50.1), `update-index --add -z --stdin` records `vendor/lib/x.rs` as a
  `100644` blob, even with a `.gitmodules` that declares `vendor/lib`. Only
  the folder itself, given as a path, becomes a gitlink (`160000`), and a
  path through `.git` is ignored ("Ignoring path", exit 0). So the record
  apart is gone: the walk goes into a nested repository like any other
  folder, and its files are recorded in the folder's steps, with the same
  attribution, the same rewind rules and the same post-condition.
  - What stays opaque is its `.git` only. It is fenced, never recorded, and
    followed by its identity (moved, renamed, gone).
  - A gitlink that a seeded index still carries is removed (`drop_nested`),
    never recorded.
  - The fence (`git_on_the_way`) lets a write through under a nested
    repository's working tree when the `.git` on the way is a known one
    (read through a `ReadRoot`, since the fenced root refuses to look at
    it), or the run's own. Any other `.git` refuses the write.
  - Removed: `archive_nested`, `put_back_nested`, `nested/<run>/…` pins,
    `NESTED_KEPT_CAP` (16) and `NestedNotKept`. A repository whose
    `.git` is gone with its folder is still `GitGone`; its files are in the
    steps, so a rewind gives them back like any file.
  - The person's edits inside a nested repository between two calls are
    kept by a rewind; the agent's are undone, as everywhere else.
- **A `.git` is the run's only when it is new by identity and by birth
  (R1).** `RunGits::proves_new`: its identity (device, inode) was never seen
  by an earlier snapshot of the run, and its birth time (`st_birthtime`) is
  after the start of the previous complete snapshot.
  - "Seen" covers every `.git` the walk met: the folder's, the nested ones,
    and the `.git` entries of skipped folders and of paths past the length.
    A `.git` moved out of a skipped folder keeps its identity, and is never
    the run's.
  - Without a birth time (a file system that has none), no `.git` is ever
    the run's, so none is ever removed.
  - A name that is not UTF-8 counts as not listed: nothing is proved
    through it.
- **A `.git` that appears between two calls is the person's (gap 2).**
  When a new `.git` is first archived, the attributor says in which window
  it appeared: during a call (the run's), between calls with no
  background process (the person's hand), or between calls with one
  running (uncertain). A rewind removes only the first. The person's is
  named `kept_by_hand`; the uncertain one is named `kept_uncertain`, and is
  removed only when the person includes the uncertain ones.
- **What git executes has a budget per git folder (R2).** The executed
  part (hooks, `config`, `config.worktree`, `commondir`,
  `info/attributes`) is read first, with a total budget (`EXEC_CAP`, 4,000
  entries) and a budget per git folder (`EXEC_PER_FOLDER`, 400). The
  person's git folders are read first, then their worktrees and
  submodules. Reaching a worktree or a module counts in the total only.
  - A git folder whose own budget runs out is marked unread
    (`<folder>/hooks/`), and so is every git folder left once the total is
    spent. The mark always differs from the other side's, so the
    comparison names it (`GitChanged`), never silently.
- **A rename back keeps the `.git`'s identity, and comes last (R3).** The
  record of a repository met under another name (`Renamed`) keeps the
  identity of its `.git`.
  - Just before the rename, both the folder and the `.git` are checked
    again by descriptor. If either changed, the renames already made are
    undone and the rewind is refused.
  - The renames happen after every refusal (git moved, unreadable
    journal, changed files), and are written in the journal
    (`Journal::renamed`) before they happen.
- **The confirmation says what it adopts (E6).** A rewind refused because
  a git folder moved names where each kept repository went (`vendor/lib is
  now at vendor/away`). It warns that confirming (`confirm-git`) adopts
  the `.git` that is now at each name, not the one moved away.

  Measured cost of a call's end (20 files per repository):

  | Nested repositories | First call | Next call | Git commands per call |
  |---|---|---|---|
  | 1 | 0.38 s | 0.33 s | 22 |
  | 10 | 0.38 s | 0.36 s | 22 |
  | 50 | 0.45 s | 0.40 s | 22 |

  The audit measured 1.66 s and 74 git commands per call with 10. The
  count of git commands no longer grows with the nested repositories
  (counted by `repo_git::GIT_COMMANDS`, a test-only counter).

## Addendum 2026-11-05: the rewind never takes a `.git` away

The audit of the addendum "a nested repository is a folder of files" rated
it 7.5/10. The unification held, but:
- **B1, B2, B3.** A birth time can be forged in both directions (`SetFile
  -d`, and `cp -p` copies it). One way, a `.git` of the person's was
  removed. The other way, a `.git` the agent planted, hooks included,
  survived a rewind.
- **R3b.** A repository renamed back was recorded as rewound without being
  written or compared: the agent's edit stayed on the disk while the step
  said otherwise.
- **A2.** A file of the person's, hidden when the run opened, was removed by
  a rewind that included the uncertain changes.

Five passes had oscillated: removing a `.git` ends up removing one of the
person's, keeping it ends up keeping one the agent planted. The person and
the agent act on the same disk, so neither an absence observed nor a birth
time is ever proof enough. The pilot decided, and this addendum records it
as a boundary.

- **The boundary of gate P1.** Gate P1 holds for working files. A `.git`
  whose identity is not that of a repository of the person's (the
  folder's own, one nested and known when the run opened, or one
  confirmed) is **foreign**. A rewind never removes a foreign `.git`, nor
  anything inside it, by itself.
  - It is named (`InsideGit`, wherever it stands, moved or not), and the
    step is uncertain.
  - The rewind's report names it (`foreignGit`) and says what to do
    (`foreignGitNote`: "A git repository appeared at … during the work.
    It was not removed: if it is not yours, delete it"). The review card
    says the same.
  - The person removes it in one explicit gesture:
    `subrosa-code timeline discard-git <run> <path>`, or the desktop-only
    command `code_timeline_discard_git` (its surface comes with C2.3). It
    is archived in the store first (pinned with the run,
    `runs/<run>/discarded-git/<id>`), then taken away file by file, each
    file only while it is still its archived content. A repository of the
    person's, anything that is no `.git`, and a `.git` past the archive's
    bounds are refused.
  - The working files of a foreign repository are working files: recorded,
    attributed and undone like any other. Only its `.git` is outside
    automatic reversibility.
  - A repository found during a run is never learnt as the person's (it
    would launder a planted one into theirs). Only a store opened for no
    run, or a run's step 0, learns the repositories that stand.
  - Removed: `RunGits` (the birth time, `proves_new`, the observed
    absence), the automatic archive of `.git` folders, `take_back_run_gits`,
    and the report's `removedGit` and `gitLeft`. The identity record is
    kept: it is how the person's repositories are recognised.
  - Considered and rejected: two proofs together (an absence observed and
    an identity never seen), with the birth time as a hint only. They still
    fail when the agent moves a `.git` out of a zone the walk never lists
    in full. No proof that one disk can give survives that. Leaving the
    decision to the person is the only rule that cannot be forged.
- **A renamed repository goes through the rewind (R3b).** Its folder is no
  longer held whole while it is renamed. Only its `.git` is held, and the
  rename is known by that `.git` met in the folder that is the
  repository's own (by identity). So what the agent or the person changes
  in it under its new name is recorded and attributed.
  - The rewind moves it back first, after every refusal, journaled and
    verified again by descriptor.
  - A strict snapshot then sees it at its name. What that snapshot shows
    under the renamed folders is the rewind's own step, observed, never
    assumed.
  - Its files then go through the rewind like any other: compared,
    exchanged, kept. A file under its name is matched with the steps that
    knew it under the agent's name, so the person's edit made there stays
    theirs.
- **A file seen late is never removed (A2).** A file first seen under a
  folder a snapshot of the run could not read or left out (`NotAdded`,
  `OverCap`, `Whole`, `Nested`) may have been there at the step a rewind
  goes back to. A rewind never removes it, even with the uncertain
  changes, and names it (`keptLate`). It can still go back to its recorded
  version if the agent changed it later. The run keeps the list across a
  restart.
- **A change between calls after a process lived is the background's
  (alert 2).** Until the next call ends, every process a call left running
  counts, even one that is dead when the write is judged. A change made
  between calls then belongs to that background (uncertain, kept unless
  asked), never to the person's hand. When nothing follows a process (one
  that escaped its guards), the change cannot be told from the person's.
  It is then taken as the person's, which a rewind never undoes either:
  the prudent side for what may be their work.
- **A repository that moved during a call (U2, U3).**
  - At each snapshot, the state of each nested repository of the person's
    is printed (`HEAD`, index, `packed-refs`, `refs/`, by `lstat`, never
    read and never run). If it moved while a call was open, the call's
    changes to that repository's files are uncertain: kept by default and
    named (`RepoMoved`). The rewind never leaves the repository in a state
    the person did not make.
  - When a rewind writes a file of a nested repository away from what its
    index holds, the report says that the repository now differs from its
    commit (`differsFromCommit`, with a note). The index is read as bytes
    (versions 2 to 4, SHA-1), never with git.
- **A large file is always named (N5).** Each file over the size threshold
  (never recorded) is followed by `lstat`. One that goes or changes is
  named by the next step (`Large`), and the step is uncertain, in a nested
  repository as anywhere. Nothing disappears in silence.

- **What a call's end costs (7).** The snapshot lists the store's index
  once (it listed it four times), and no longer gives git a file whose
  `lstat` in the walk is still the one the index recorded: inode, size,
  mtime and ctime (a write always changes the ctime), unless the file was
  written in the same moment as the index (git's "racy" case). Only what
  changed is hashed and written; the post-condition still checks every
  file the walk met. The walk keeps each file's `lstat`
  (`Survey::stats`); the index is read as bytes (`git_index::entries`).

  Measured on a machine never idle (another suite running, load 6 to 7):

  | Folder | Before | After | Git commands per call |
  |---|---|---|---|
  | One nested repository of 20,000 files | 1.4 to 2.0 s | 0.91 s | 22, then 16 |
  | 10 nested repositories of 20 files | 0.46 s | 0.32 s | 22, then 16 |
  | 50 nested repositories of 20 files | 0.63 s | 0.39 s | 22, then 16 |

  Where the 0.76 s of one snapshot of 20,000 files go now: the walk
  (0.19 s), comparing each file with the index (0.21 s), the rest of the
  walk's listing (0.14 s), two index listings (0.09 s), `write-tree`
  (0.06 s). Both remaining parts grow with the number of files. The next
  step, not taken here, is to skip a folder whose own `lstat` has not
  moved.

## Addendum 2026-11-05: what the report names, the person's gesture undoes

The audit of the addendum "the rewind never takes a `.git` away" rated it
8/10. The boundary held: no `.git` of the person's is removed any more, and
R3b, A2, U2, U3 and N5 held. But gate P1 still failed on files of the agent
that no gesture could undo, and on one place a forged file could take the
app's memory.

- **Every spelling of a `.git` is removable (F4).** `discard-git` takes any
  name git takes for `.git` (`git_names::is_dotgit`: `.GIT`, `GIT~1`,
  `.git.`, …), with the same refusals, the archive first and the removal
  compared file by file. Whatever the report names as a foreign `.git`,
  the gesture can remove.
- **Seen late only where the folder stood (K1).** A file first seen under a
  folder a snapshot could not read is kept by a rewind only when that
  folder stood at the step the rewind goes back to: in its tree, or under
  what its snapshot left out. A folder the agent made after the step, then
  hid and showed again, is the run's: what it holds is undone. When the
  run was taken up again and that snapshot's record is gone, the folder is
  taken as standing (the side that keeps).
- **A repository that moved during a call is undone and named (R1).** The
  pilot's decision, against U2's earlier rule:
  - By default, a rewind undoes what a call changed in a nested repository
    of the person's whose `HEAD`, index or refs moved during that call,
    like any change of the call.
  - The report and the review card name the repository: "The repository …
    changed branch or commit during a call: its files were put back as
    before that call. If that was you, run your git command again."
  - Everything stays in the store, so the rewind can itself be undone.
  - `rewind --keep-moved-repos` (and the desktop command's
    `keepMovedRepos`) keeps them as the call left them, the earlier
    behaviour.
  - The limit, stated: nothing tells a `git checkout` of the person from a
    `git commit` of the agent made during a call. Undoing by default keeps
    the agent from hiding its change behind a commit. The person's own git
    command, if it was theirs, is one command to run again.
- **The index reader is bounded (IDX).** At most as many entries as the file
  can hold (63 bytes each), names of at most 4,096 bytes, and all names
  together within the smaller of 16 MiB and eight times the file. A forged
  version 4 index, each name the previous one plus a byte, would otherwise
  decode to names that grow with the square of its entries (about 500 GB
  for 64 MiB). Past any bound the index is not read, and the report says
  so (`unreadIndex`, "The index of … could not be read").
- **A `.git` of unknown origin asks once more (D2).** The run records where
  each foreign `.git` comes from, the first time it meets it, by identity:
  - `foreign` when it appeared where the walk sees everything;
  - `unknown` when it was met at the start, or under a folder a snapshot
    could not read or left out (it may have been there before the run).
  `discard-git` removes the second only with a second confirmation
  (`--unknown-origin`, the desktop command's `unknownOrigin`). The limit:
  a `.git` moved out of a folder no snapshot ever lists in full reads as
  `foreign`. The archive taken first is what keeps it.
- **A write after the process died is the person's (P1).** The attributor
  keeps when it first saw each followed process dead. A change between
  calls whose ctime is later than that (the kernel sets the ctime; the
  agent cannot set it back) was not that process's: it is the person's
  again, by hand.

## Addendum 2026-11-06: a removal by descriptor, and a record that outlives the session

The audit of the addendum "what the report names, the person's gesture
undoes" rated it 8.5/10. Gate P1 held within one session, not across a
taking up of the run, and `discard-git` could report "whole" while 1,492
files of the `.git` stood elsewhere.

- **What each step's snapshot hid is kept with the run (K1b).** The folders
  a snapshot could not read or left out are kept per step with the run's
  record (`KeptMissed::step_hidden`, from `hidden_from`), not only in the
  session's memory. The run is let go after ten minutes of quiet and taken
  up again at the next message, and an agent can wait for that (`sleep
  900; chmod 755 hid`). A rewind taken up again still knows whether a
  hidden folder stood at the step.
  - The record is written with the run's other records, at its first
    snapshot after the start. A run let go before any call keeps none.
  - When the record is missing all the same (a run an earlier version
    began, or one let go before any call), a file seen late is not kept as
    seen late. It is uncertain:
    kept by default, undone with the uncertain changes, and named
    (`lateUnproven`).
- **`discard-git` removes by descriptor, and says the truth (G2).**
  - The `.git` first leaves its name whole: it is moved, by descriptor and
    never over anything, to a quarantine name beside it (`.subrosa-discard-
    <id>`), only while it is still the one checked.
  - It is archived from there (its blobs in one `git fast-import`, not one
    process per file), then emptied through one descriptor held on it
    (`Root::empty_held`): every folder in it is opened from its parent's
    descriptor, never by a path from the root again.
  - Each file is held open, read, compared with its archive, checked to
    still be the entry at its name, and unlinked. It counts as removed only
    when the held inode has no link left (`st_nlink == 0`).
  - A file no longer at its name, or still linked under another, is "gone
    elsewhere": named (`elsewhere`), never counted as removed.
  - The `.git` itself goes last, by its parent, only while its name still
    leads to it. Nothing above it is ever touched. Renamed meanwhile, it
    is named `elsewhere` (`""`), and the report is not "whole".
  - The earlier way around ("gone" judged by what stands at the name) is
    removed: it hid a removal that was not whole.
  - A folder's link count is not used: on APFS a removed folder still
    reports two links. A folder counts as removed when its `rmdir`, by its
    parent and after its identity was checked, succeeds.
  - Cost: 1,500 files in 0.55 s (39 s before).
- **A removal never takes away a folder the step has (the climb).** A
  removal set aside and settled took away every parent folder it emptied,
  up to the top (`Aside::settle`). For `discard-git` that took away the
  `.git`'s own parent. For the rewind, a folder the target step has could
  be emptied by a removal, taken away, then made again by a write: another
  folder, its mode and identity lost. Now a removal takes away at most
  the folders, from the deepest, that the target step does not have
  (`Aside::climb_at_most`), and the rewind computes that bound for each
  removal. An empty folder the person had at the step is still not known
  to the store (it records files only), and can still go: the limit,
  stated.
- **The R1 card says it plainly.** The note and the review card say that a
  `git checkout` of the person's during the call is undone too by default,
  and that `--keep-moved-repos` keeps it.

## Addendum 2026-11-06: a removal that survives a stop, and the empty folders of a step

The audit of the addendum "a removal by descriptor, and a record that
outlives the session" rated it 9/10: gate P1 held, a taking up of the run
included. Three points stood between it and the end:
- **Q1.** A `discard-git` stopped between the quarantine and the emptying
  (a process killed) left the quarantine, whose files the next snapshot
  recorded as the person's.
- **Q2.** An empty folder of the person's went with the agent's file a
  rewind took away: the store records files only.
- The archive was read by the quarantine's name, not through the
  descriptor held on it.

- **The quarantine is journaled (Q1).** Before the `.git` moves, a record
  is written and synced in the store (`discards/<id>.json`): its path, its
  quarantine name and identity, and, once pinned, its archive.
  - At the next snapshot, before its walk (where a stopped rewind's
    journal is settled too), each record is settled. Archived, the
    quarantine is emptied, compared with the archive, by descriptor. Not
    archived, it goes back to its name when the name is free. Either way
    the `.git` is named (`DiscardStopped`).
  - One that cannot be settled now (not archived, its name taken since)
    stays where it is, journaled and named.
  - A quarantine is never recorded as files of the folder: the walk leaves
    out the quarantines a record lists, by their record, never by the
    shape of their name.
  - Tested by stopping the gesture at each of its points, and inside the
    emptying, then taking the run up again.
- **The empty folders of each step are kept (Q2).** The walk already lists
  every folder it reads; the ones that hold nothing are kept with the run
  (`step_empty`), and only when the list changes. A removal never takes
  away an empty folder the target step had. When the record is missing (a
  run an earlier version began), no folder on the way is taken away: the
  side that never takes one.
  - Measured: a call's end on a tree of 20,000 files and 5,000 empty
    folders takes 0.81 s, against 0.72 s on 20,000 files alone (load 2 to
    3). The empty folders cost the walk of their own folders, and one pass
    over the names it already holds.
- **The archive is read through the held descriptor.** The quarantine is
  opened once, right after the move, and checked to BE the `.git`; it is
  archived and emptied through that descriptor, whatever its name becomes
  meanwhile. A `.git` that is a file is read through a descriptor held on
  it at the same moment.

## Addendum 2026-11-06: a quarantine is out of the walk only during the gesture

The audit of the addendum "a removal that survives a stop" rated it
8.5/10: Q1, Q2 and G2b held. But the previous addendum's rule "one that
cannot be settled now stays where it is, journaled", with the walk leaving
it out by its record, was exploitable (A3). The agent filled its `.git`
past what an archive holds and kept taking its name back. The quarantine
then stayed journaled forever, out of the walk, and the agent hid files in
it that no gesture undid. This addendum replaces that rule.

- **A quarantine is out of the walk only during the gesture (A3).** Every
  snapshot settles the records of `discard-git` first, and each record
  ends there, settled or not.
  - What cannot be emptied or put back is given back to the walk as an
    ordinary folder, named where it stands (`DiscardStopped` with its
    path). It is the `.git` of someone else, checked by its identity, and
    nothing justifies fencing it.
  - When the gesture itself cannot archive it and its name was taken
    meanwhile, the person is told where it now stands and that they can
    delete it there.
  - What the agent writes into it afterwards is a working file like any
    other, recorded and undone by a rewind.
- **What stays of a settled quarantine is the background's (Q1c).** The
  files a settlement gives back to the walk were the agent's `.git`: the
  step that records them is `Background` (uncertain), never `Hand`.
- **An unreadable record (Q1b)** is named (`DiscardStopped` on `.`). Every
  folder of a quarantine's shape is then a foreign `.git`: named, never
  recorded as files of the folder, removable by `discard-git`.
- **The record of empty folders is kept by differences, and bounded (E).**
  For each step where they changed, only the folders that appeared and
  those that went are kept. The record holds at most 10,000 entries per
  run. Past that it stops, and a rewind to a step past it takes no folder
  away. It says so (`emptyFoldersUnknown`).
  - Measured on the audit's case, 20,000 empty folders and one more at each
    call: the record stays at about 2 KB (it stops at the start), against
    1.68 MB after five calls before. A call's end takes 0.8 to 0.95 s
    (load 2 to 3).
- **A rewind settles what it sets aside by batches.** Each entry a rewind
  sets aside holds descriptors (its folder and the folders on the way)
  until it is settled. A rewind that removed every file of a large folder
  (the 4,100 files of A3's `.git`, now ordinary files) held them all at
  once, used up the process's descriptors, and made other work of the
  process fail (`EBADF`, `EMFILE`). It now settles every 128 entries.

## Addendum 2026-11-06: every entry set aside is read again before any goes

The audit of the addendum "a quarantine is out of the walk only during the
gesture" rated it 9/10. Gate P1 held, and a rewind of 20,000 files under a
limit of 256 descriptors succeeded. Three points stood between it and the
end:
- **L.** Settling by batches (the previous addendum) widened the window of
  the rule "read again before it goes" to the whole rewind (23 s on 20,000
  files). A write that a process kept open made into a file of the first
  batch, while the rewind went on, landed on an inode already removed:
  lost, unsaid.
- **RQ.** `discard-git` accepted, while a record of a quarantine could not
  be read, any folder whose name had a quarantine's shape: a folder of the
  person's named that way could go.
- **The blocked writes' loop** was not bounded like the two others.

- **Every entry is read again only once all are set aside (L).**
  - The entries a rewind sets aside are kept in one place
    (`SetAside`, the only function that bounds their descriptors, for
    every loop). Past 64 descriptors held, a batch lets go of its
    descriptors and keeps only the entry's name, its temporary name and its
    identity (device and inode) (`Aside::detach`).
  - Removals and writes are all set aside first. Only then is each entry
    opened again by its name, checked to still BE the one set aside, read
    again, and removed or put back (`Root::settle_detached`). One whose
    identity no longer matches is kept where it is and named
    (`changedSince`), never removed.
  - Removals are no longer settled before the writes. A write a folder
    blocks waits until everything is settled (which takes the emptied
    folders away), then is tried once more, bounded the same way.
  - The window of a late write is now the settling alone, not the rewind.
    Tested with a write into a file of the first batch made when the
    second batch lets go.
- **A quarantine is taken only by its recorded identity (RQ).** `discard-git`
  takes a quarantine only when a readable record names it and its identity
  is the one the record holds, on a way that holds no `.git`. The shape of
  a name never opens the gesture. With a record that cannot be read, a
  folder of a quarantine's shape stays named (a foreign `.git`, never
  files of the folder), and the person removes it themselves.
- **The bound holds for every loop.** Tested with 300 files the agent
  turned into folders, rewound in a process limited to 256 descriptors.

## Addendum 2026-11-06: a print instead of the bytes, and every settling said

The audit of the addendum "every entry set aside is read again before any
goes" rated it 9/10. P1 held, L, RQ and the blocked writes held both ways.
It found:
- **M.** Keeping every entry set aside until the settling kept its bytes
  too: a rewind that took away 600 MiB peaked at 643 MiB (167 MiB before).
- **S5, S6.** A settling refused (a parent replaced by a link) was silent.
  A write whose entry set aside changed dropped its name from `restored`,
  though the name held what the step had.
- **Q1b without a gesture.** With a record that cannot be read, a file the
  agent put in the quarantine was out of every gesture.

- **What is set aside is kept by its print (M).** An entry set aside keeps
  its print (its blob id, as git names it, and its kind), never its bytes
  (`replace::Print`): its bytes are in the store already (the rewind's
  fresh snapshot, or the judge that kept them). The settling reads the
  entry again in a stream, prints it and compares. Only an entry that
  changed is read whole, once, for the judge to keep it. The same rewind
  now peaks at 40 MiB; a test runs it in a process of its own, under a
  ceiling of 250 MiB.
- **Every settling is said (S5, S6).**
  - One that cannot be done (the way to the entry refused, an error) is
    named (`notSettled`, with its reason in `refusedReasons`). What was
    set aside stays where it is.
  - For a removal, an entry that is no longer the one set aside is kept
    and the name is `changedSince`. For a write, the name stays in
    `restored` (it holds what the step had), and what stood there before,
    set aside and changed since, is named apart (`asideChanged`).
  - Tested: another entry in place of the one set aside, a hard link to it
    (the same inode, its bytes kept under the other name), and a parent
    replaced by a link.
- **A quarantine has a second witness (Q1b).** With its record, the gesture
  writes a second file in the store (`discards/<id>.witness`): the
  quarantine's identity and name. When the record cannot be read,
  `discard-git` knows the quarantine by the identity its witness holds,
  never by the shape of its name, and the record and witness end with the
  gesture.

## Addendum 2026-11-06: removed only while it is still the one printed

The audit of the addendum "a print instead of the bytes" rated it 9/10. P1
held, the peak memory stayed at 37 MiB. Two points remained:
- **P1.** A write made while the settling printed an entry (or between the
  print and the removal) went with it, unsaid: the removal acted on the
  name, without checking the entry again.
- **W.** The witness of a quarantine counted as an authority of its own: a
  witness with no record, or one contradicted by a readable record, opened
  `discard-git` on a folder of the person's (W1, W2), the door RQ closed.

- **An entry goes only while it is still exactly the one printed (P1).**
  Before printing an entry, the settling takes its stamp (device, inode,
  size and the time its inode last changed, which every write changes and
  no program sets back). It removes the entry only if the print matches
  and, just before the removal, the stamp is still the same. Otherwise the
  entry is a changed one: read whole, kept by the judge, put back at its
  name and named (`changedSince`). What remains is a write landing between
  that last look and the removal: microseconds, not the time to read the
  file. Tested with one byte written, of the same length, during the print.
- **A witness counts only for its own record (W).** A witness is heard
  only when the record of the same id is there and cannot be read. A
  witness with no record, or whose record can be read, is never heard:
  the record is the authority. Such a witness is named (`DiscardStopped`
  on `.`), never received. Tested with W1 (a witness alone) and W2 (a
  witness of another id beside a readable record).
- A gesture's end also removes its witness written aside
  (`<id>.witness-tmp`), left by a stop before its rename.

## Addendum 2026-11-06: nothing freezes the folder without a gesture to lift it

The audit of the addendum "removed only while it is still the one
printed" rated it 8.5/10. P1, W and the witness written aside held. One
point remained, and it was a cliff (X1): a witness left without its
record, or a record of `discard-git` that cannot be read, named
`DiscardStopped` on `.`. An entry on `.` covers the whole folder: from
then on no rewind put anything back or took anything away, no gesture of
the app lifted it, and the steps still read as sure. A witness alone was
born of a stop between the first two removals of the gesture's end.

The rule now: **no state of the store may freeze the rewind of the whole
folder unless a gesture of the person's is there to lift it.**

- **A record ends last.** The gesture's end removes the witness written
  aside, then the witness, then the record. A stop between them leaves a
  record without its witness, the ordinary state the next opening settles,
  never a witness alone. Tested with a stop after each removal, then a
  rewind that puts back and takes away.
- **A witness alone freezes nothing.** It can no longer be heard (W). At
  the next opening it moves to `discards/set-aside/` (kept, never read
  again, as `set_aside_unreadable` does for a rewind's journal), and the
  quarantine it names is named once (`DiscardStopped` on that path), an
  ordinary folder of the walk. Never an entry on `.`.
- **A record that cannot be read is a reason, never a freeze.**
  `DiscardStopped` hides nothing: a rewind's `not_seen` never holds it, so
  rewinds put back and take away while it lasts. On `.` it is a miss that
  persists: every step is partial and says why (`DiscardStopped`), not only
  the rewind's report. The files under a quarantine's shape stay named
  `InsideGit` (removable by `discard-git`), as since the 37th pass.
- **The gesture: `set-aside-discard`.** `subrosa-code timeline
  set-aside-discard <run> <id>`, and the desktop-only Tauri command
  `code_timeline_set_aside_discard`. It moves the record, its witness and
  its witness written aside to `discards/set-aside/`, the record last, and
  is refused for an id that is not one of an unreadable record (the
  refusal lists those that are, and the steps name the folder). The
  quarantine its witness named is an ordinary folder at the next snapshot,
  named once; what it holds is recorded as a change no call made
  (`Background`), kept by a rewind unless the uncertain changes are asked.
- **The other states on `.`, under the same rule.**
  - A rewind's journal that cannot be read (`SetAside`): the rewind is
    refused, and `set-aside-journal` lifts it (tested: it puts back and
    takes away again).
  - The person's `.git` unverified or moved (`GitUnverified`, `GitMoved`):
    refused until it is put back, or `confirm-git` (tested).
  - `Complained` (git said something, a name not UTF-8) and `More` (the
    reasons capped) are reasons, never in `not_seen`.
  - `Failed`: a snapshot that could not be taken. The rewind's own
    snapshot is strict, so a rewind is refused (`code_timeline_unseen`, try
    again) rather than run blind; nothing stays.

A limit, said and not tested: a write through a shared memory mapping
(`mmap`) does not always change the time the inode last changed before its
pages are written back. Written after the print, it can escape the stamp
checked before the removal (P1). An agent's program that writes this way
while a rewind takes its file away may lose that write; its earlier
contents are in the store, and the file's going is seen at the next step.

## Addendum 2026-11-06: a folder given back to the walk is known by the walk, never by a witness

The audit of the addendum "nothing freezes the folder without a gesture to
lift it" rated it 9/10, with nothing blocking. Two points of polish remained:
- **T3.** With a record and its witness both unreadable, the gesture
  `set-aside-discard` left nothing to say where the quarantine was. Its
  content, the agent's `.git` and anything put there while it was hidden,
  was then recorded as the person's hand and kept by every rewind. How a
  folder given back was attributed depended on a control file of the store.
- **Measures.** The gesture with both files unreadable had no test, and
  `Complained` from a name that is not UTF-8 was checked by reading only.

- **What a folder that leaves `InsideGit` for the walk holds is caught up
  (T3).** Whatever let it go (a record set aside, its witness readable or
  not), the snapshot knows it by its own record of misses: a path missed
  as `InsideGit` before and no longer now. It is caught up like a folder
  that could not be read: a background's change outside a call, uncertain
  in a call's step, never the person's hand, and undone with the uncertain
  changes. A folder named `DiscardStopped` (a quarantine given back, a
  witness alone) is caught up the same way, in a call's step too. The
  previous set of quarantines given back (`from_quarantine`) is gone: one
  rule, held by the walk's own record. The `.git` of the person's and a
  nested repository still are never caught up when they go.
- **Measured.** The gesture with a record and its witness both cut in half:
  both set aside, no `.given`, the folder no longer named, and a rewind puts
  back and takes away. `Complained` from a name that is not UTF-8, through a
  fake of the walk declared as such (`FAKE_NOT_UTF8`, tests only): no volume
  of macOS keeps such a name (APFS refuses it, HFS+ and FAT rewrite it as
  `%FF`, measured on disk images). The folder is named, the steps say so,
  the rewind puts back and takes away, and the file is never touched.

## Addendum 2026-11-06: what a tree holds is never hidden by a broken record

The audit of the addendum "a folder given back to the walk is known by the
walk" rated it 9/10. T3 was closed without a control file. One point
remained:
- **R1.** While a record of `discard-git` could not be read, the shape rule
  of Q1b took out of the walk every file under a folder named like a
  quarantine, including files the trees already held. A folder of the
  person's of that shape then lost its files in the step (shown as removed
  by the person's hand while they stood on the disk), and the catch-up of
  T3 brought them back uncertain: a rewind with the uncertain changes to a
  step of the fault removed them.

- **The shape rule hides only what no tree recorded.** A file the last
  tree holds stays in the walk through the fault, recorded and attributed
  as ever (the person's edit is the person's). A file absent from the last
  tree is new to the timeline, wherever an earlier tree had it (its going
  was recorded), and is hidden under the shape like any other until the
  record is set aside. A folder whose files the trees all hold is not
  named `InsideGit` at all.
- **The catch-up takes only what no tree held.** When a folder leaves
  `InsideGit` (or is named `DiscardStopped`), the files the last tree held
  under it are listed once (`caught_known`, as long as its catch-up lasts):
  a change to one of them keeps its own attribution, by its window, and
  only the files no tree held are a background's change, uncertain, undone
  with the uncertain changes.
- Tested with the auditor's R1 (no step of removal, the edit the person's,
  and a rewind with the uncertain changes keeps every file of the folder)
  and with a file made through the fault beside an edit of a known one at
  the moment of the gesture: only the new file is caught up.

## Addendum 2026-11-06: after a rewind, the index holds what its step holds

The audit of the addendum "what a tree holds is never hidden by a broken
record" rated it 9/10. R1 was closed, and the choice of the last tree
over every tree was held sound. One point of implementation remained:
- **RW.** The shape rule read the store's index, the record of what the
  last snapshot indexed. A rewind builds its step's tree in an index of its
  own and left the store's index as it was before. After a rewind through
  a record that cannot be read, what it put back under a folder of a
  quarantine's shape was unknown to the next snapshot: hidden again, and
  shown as removed by the person's hand.

- **The index follows the rewind.** Once the rewind's tree is built, the
  same entries are set in the store's index (`index_with_entries`, under
  the store's guard): the index holds what the last tree holds. The entries
  it sets carry no stat, so the next walk hashes them again rather than
  trust a cache it did not take. Chosen over passing the last tree to the
  shape rule, because the index has other readers with the same lag:
  - the shape rule of Q1b (what no tree recorded);
  - the rebuilt folders the timeline follows (`node_modules`, `target`
    and the like, followed when the index tracks a file in them): by
    reading, a file a rewind put back there was not tracked (not tested);
  - the walk's add (what is new, what is gone, git's stat cache).
  Every one now reads the last tree after a rewind. No other place moves
  the last tree past the index: every other step's tree is a snapshot's,
  taken through the index, and the step of a stopped rewind is followed in
  the same record by the snapshot's tree.
- Should the index fail to follow (logged), the walk still reads the disk:
  the next snapshot is the previous behavior, never worse.
- Tested with the auditor's RW: a rewind through the fault puts a file
  back under a folder of that shape; no later step shows it gone, and the
  folder is not named.

## Addendum 2026-11-23: one completion past the budget, and the billed amount

A real run with a budget of $0.02 stopped at $0.0282 billed while its stop
sentence said $0.0244: the wrap-up allowed three completions past the
budget, and the sentence was written before the last one was metered. The
wrap-up now allows one completion past the budget (the agent's conclusion,
`WRAP_UP_COMPLETIONS = 1`, in the app as in the CLI); three refused calls
and 180 seconds still end it. The CLI writes the budget's stop sentence once
the run's last completion is metered, with the amount the last usage
received billed (`run.finished`'s `cost_usd`), so the sentence and the bill
agree.

## Addendum 2026-12-01: the git layer's paths are plain under Windows (L362)

`repo_git` found a repository with `std::fs::canonicalize` in five places:
the folder `inspect` starts from, a `.git` file's target, the worktree's
own `gitdir` file (`names_back`), a `commondir`, and a view's folder. Under
Windows that call answers a verbatim path (`\\?\C:\...`). Measured on the
PC (`ardanwen`, git 2.56, a real repository and a real linked worktree):
every one of the five came back verbatim, `Location.toplevel`,
`git_dir`, `common_dir` and `View.folder` included; `git -C <verbatim>`
and a view's `GIT_WORK_TREE` accept it, but `GIT_DIR=<verbatim>` does not:
`fatal: not a git repository: '\\?\C:\...\.git'`, exit 128. `on_repository`
(the panel's and the timeline's git) hands exactly that to git, so no
command of a repository the layer had found ran under Windows, and the
C7.7 tests that go through git were skipped there for that reason.

The five calls now go through one function, `repo_git::canonical`, which is
`dunce::canonicalize` (already in the lockfile): the plain spelling when it
names the same place, the verbatim one when only it can, and
`std::fs::canonicalize` elsewhere. `repo_git_windows_tests.rs` runs a real
git in a real repository and worktree: before the change three of its four
tests fail (the paths are verbatim; `on_repository` is refused with exit
128); after it all pass.

## Addendum 2026-12-03: the review hides a change as shape only in a closed list of languages

**Context.** The review by hunk can hide a hunk as "shape only" (a
reindentation, trailing spaces, blank lines). That is false inside a string
literal that spans lines: there the blanks are content. A hunk cannot know
whether it begins inside a string opened above it, so the file's whole text
is read (Rust, `code_review/strings.rs`, sent with each change as
`multilineStrings`), and a hunk whose changed lines touch such a string is
shown as a real change.

**What failed.** The first version lexed C, C++, Java, C#, CSS and JSON. Three
security reviews in a row found a construct that opens or closes a string
without that lexer seeing it: the preprocessor and its digraphs and
trigraphs, a backslash then blanks then a line break, `#include <...>`,
`#if` branches that C# never lexes, `$$"""` holes, Java's `\u0022` decoded
before lexing, string templates, CSS unquoted `url()` and escapes, unusual
line separators. Each fix invited the next find. A home-made lexer will not
see all of a language.

**Decision.** "Shape only" is possible only for a CLOSED list of languages
whose every way to open or close a string the lexer models. The list is one
entry, Rust (`LEXED_EXTENSIONS` in `strings.rs`, `LINE_LAYOUT_FREE` in
`hunks.ts`), held equal by a test on each side and frozen by a test that
names it. Every other language is never shape only: C, C++, Objective-C, C#,
Java, CSS, JSON, Kotlin, Swift, shell, YAML, Python, Go, JavaScript and
TypeScript show a change of indentation as a real change. Within Rust,
anything not modeled returns "unknown" (`None`) and so never shape: a
control character, a space that is not ASCII, a lone carriage return, a
string prefix Rust does not define, a backslash outside a string, an
unterminated string or comment, a side that is too large or not UTF-8.
Python, Go, JavaScript and TypeScript, proposed for the list, stay out:
indentation is syntax in Python, and the other three have no lexer here
(template literals with `${`, regular expression literals). A language
joins the list with its lexer, its tests and its mutants, never before.

**Cost.** Reformatting C, Java, CSS and JSON files is shown, where it used to
be foldable. That is the safe side of a review whose job is not to hide a
change.

**Proof.** Mutants of the lexer and of the webview's list (adding a language
to either list, or swapping one) are killed by the frozen-list tests.

## Addendum 2026-12-05: a deleted `.git` copied back can pass for the repository under Linux

**The limit.** G1 knows the person's git folder by its device and inode,
and the addendum above says a copy of the real one, "another inode", is
named `InsideGit`. That holds while the original still exists when the copy
is made, or when it was moved (`mv` keeps the inode). It does not hold under
Linux when the original is **deleted** first: ext4 hands the freed inode to
the next folder made, so the copy takes the original's number (5 times in 5
on the build machine, ext4, git 2.47, test hygiene audit of 2026-12-05). The
copy, with whatever it carries (hooks, a config), is then the repository
for the timeline: neither `GitMoved` nor `InsideGit`, the step stays sure,
and a rewind is not refused.

**What limits it.** The code rules class `.git` as protected: a readable
command that writes or deletes in it is asked of the person. The timeline
is the defense in depth for what the rules do not read (a script). macOS
(APFS) does not give an inode back this way, and Windows has no identity
here: only the Linux command line and `subrosa-code serve` are concerned.

**Not fixed now.** The Windows lot changes `shadow_git` at the same time,
and the identity is its to change. The way out is to add the folder's
birth time (`statx` btime, `Metadata::created()`) to `GitIdentity`: the
audit's probe found it different for every copy.

**Held by a test.** `a_git_folder_deleted_then_replaced_by_a_copy_is_not_the_repository`
(`git_identity_tests.rs`) asserts what G1 promises for a deleted then
copied `.git`. It runs on macOS, and is ignored under Linux with this
addendum as its reason, until the birth time is in the identity; then the
`ignore` goes. (`a_git_folder_replaced_by_a_copy_is_not_the_repository`
keeps the original until the copy stands, so it tests "another inode" on
every system.)
