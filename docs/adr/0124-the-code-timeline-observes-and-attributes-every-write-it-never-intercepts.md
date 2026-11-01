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

## Addendum 2026-10-25: an inventory of what git reads, and views for everything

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
