# ADR-0125: Feedback after an edit runs in the jail

Date: 2026-10-24. Status: accepted. Lot C1.3 of the Code plan, its
environment half (language-server diagnostics, builds and tests under the
jail); the formatter and the tree-sitter veto are added to this record by an
addendum when the next lot ships them. Builds on
[ADR-0014](0014-per-session-working-folder.md) (the working folder grant),
[ADR-0122](0122-the-code-plan-is-measured-on-a-local-bench.md) (the bench)
and [ADR-0123](0123-code-events-are-one-neutral-contract-with-two-adapters.md)
(the headless runtime). No migration.

## Context

The pinned Hermes already returns a language server's errors to the model
after `write_file` and `patch` (`agent/lsp/`, read in
[hermes-code-surface.md](../hermes-code-surface.md) §2), and already runs the
project's builds and tests through its terminal. In Sub Rosa neither worked:

- the runtime of an app started from the Dock has the launchd `PATH`, so
  every install logged "npm not on PATH" and no server ever started;
- with npm on `PATH`, the install still failed: npm writes `~/.npm`, Go
  writes `~/go` and `~/Library/Caches/go-build`, Cargo writes
  `~/.cargo/registry`, and the Seatbelt profile denies all of them;
- an install that did run happened inside the first edit's 8 s baseline
  budget, and a timeout there marks the server broken until the runtime
  restarts;
- TypeScript 7 (this repository's, and npm's latest) has no `tsserver.js`,
  which typescript-language-server needs;
- on the P0 bench, a Rust task in Sandboxed mode could not compile at all.

The plan's invariant is that language servers run inside the jail
(rust-analyzer runs build scripts, tsserver loads project plugins), and that
nothing is added as a managed Hermes patch.

## Decision

1. **One runtime environment, for the app and the CLI**
   (`src-tauri/src/code/toolchain.rs`, `apply_runtime_env`, called after
   `apply_isolated_hermes_env` by the app's spawn and by
   `hermes_bridge/headless.rs`):
   - `PATH` is the person's login-shell `PATH` (read once per app process
     with `$SHELL -l -i -c` under a Seatbelt profile that refuses every
     write, because the startup files it sources can sit in a folder the
     jail writes; bounded to 5 s, between markers), then the usual
     install folders that exist, then what the app inherited, then the
     system folders, and Hermes' own Node last as a fallback.
   - Every cache points inside the runtime's home, which the jail lets it
     write: `npm_config_cache`, `PIP_CACHE_DIR`, `UV_CACHE_DIR`, `GOPATH`,
     `GOMODCACHE`, `GOCACHE`, and a `CARGO_HOME` of its own
     (`$HERMES_HOME/cache/...`).
   - Cargo builds into `CARGO_TARGET_DIR=$HERMES_HOME/cache/cargo-target/<folder>-<hash>`,
     one per working folder: a plan run, which cannot write its folder, can
     still build and test it, and a run never fights the person's editor for
     `./target`.
   - `RUSTUP_HOME` stays the person's; `RUSTUP_AUTO_INSTALL=0` makes a
     toolchain the project pins and the machine lacks fail at once.
   - The environment hint tells the model that builds land in
     `$CARGO_TARGET_DIR`.
2. **The toolchains are read and run, never written.** The profile denies
   writes to `~/.cargo/bin` and the rustup home by name, after every grant,
   so even a working folder that spans `~/.cargo` leaves them read-only (the
   last matching rule wins). Reads stay open. Cargo's registry tokens
   (`~/.cargo/credentials.toml`, `~/.cargo/credentials`) join the credential
   stores the jail denies outright: a build never needs them. The profile's
   text moved, unchanged otherwise, to `hermes_bridge/sandbox_profile.rs`.
3. **The `lsp:` key is written explicitly** at every spawn (`lsp_config_block`):
   `enabled: true`, `wait_mode: document`, `wait_timeout: 5.0`,
   `install_strategy: auto` (Hermes' own install, now able to succeed in the
   jail, stays the fallback), and per server:
   - `typescript`: a launcher the app writes beside the Hermes home
     (`<data>/code-toolchain/typescript-lsp`, a folder the jail cannot write,
     so a run cannot rewrite what Hermes executes). From the server's root it
     looks for the project's TypeScript: without `tsserver.js` (TypeScript 7)
     it runs the project's `tsc --lsp`; otherwise typescript-language-server,
     which loads the project's own tsserver;
   - `pyright` and `gopls`: the preinstalled binaries, used when present;
   - `rust-analyzer`: the toolchain's real binary when the machine has one
     (rustup's proxy is resolved with `rustup which`, because it exists on
     every rustup machine and fails without the component), else
     `disabled: true`. It is never downloaded.
   The key is the same in both modes and with or without a working folder:
   Hermes gates the servers on a git worktree itself.
4. **Servers are preinstalled in the background, under the runtime's own
   jail** (`start_preinstall`): at each runtime start with a working folder,
   the folder's markers (two levels deep) decide what is needed, and the
   pinned packages are installed into `$HERMES_HOME/lsp/subrosa`
   (typescript-language-server 6.0.2 with TypeScript 6.0.3, the last line
   with a `tsserver.js`; pyright 1.1.414; gopls through `go install` with
   `GOBIN` there). One install at a time per app process, `--ignore-scripts`,
   logged to `$HERMES_HOME/logs/lsp-preinstall.log`, nothing waits for it.
   A separate prefix from Hermes' own `lsp/`, so a first edit that beats the
   preinstall and installs by itself never shares an npm tree with it. In
   Full mode the runtime is unjailed, and so is its preinstall.
5. **The app starts no language server.** The only programs it runs outside
   the jail for this are the person's login shell (to read `PATH`) and
   `rustup which`. Hermes starts every server, inside the jail.
6. **Measured, free, on this machine** (the numbers are in
   [hermes-code-surface.md](../hermes-code-surface.md), "Measurements"):
   `scripts/code-eval/lsp_latency.py` runs inside the real profile with the
   real environment, `lsp:` key and preinstall
   (`cargo test --lib --features code-cli lsp_latency_under_the_jail -- --ignored --nocapture`),
   and times `ShellFileOperations.write_file`, the path of Hermes' own
   tools. On 2026-10-24 the delay from an edit to its diagnostics has a p95
   at most 0.51 s for TypeScript (both servers), Python and Rust: the P1 gate
   (1.5 s) holds.

## Consequences

- Rust in Sandboxed mode builds and tests now; the jail tests
  (`hermes_bridge/toolchain_jail_tests.rs`) run `cargo test` on a crate and
  `npx tsc --noEmit` on a project under the real profile, and check that a
  write to `~/.cargo/bin` fails, also when a grant spans `~/.cargo`.
- The runtime's Cargo home downloads a project's crates once (network and
  disk under `$HERMES_HOME/cache`); the app's home and the CLI's each have
  their own. A tool installed with `cargo install` from a run lands there,
  not in `~/.cargo/bin`.
- The first run in a TypeScript or Python folder downloads about 4 packages
  from npm (3.5 s measured); a folder without npm on the person's `PATH`
  falls back to Hermes' in-jail install at the first edit.
- typescript-language-server pays 5 s on about half the edits: when Hermes
  takes the baseline of a file whose content the server already holds, the
  server apparently publishes nothing new, and Hermes waits its full 5 s
  before the write (19 of 39 warm edits in the measurement).
  The diagnostics after the write are not delayed (p95 0.51 s), the edit as
  a whole is (p95 5.5 s). TypeScript 7's `tsc --lsp` and pyright republish
  and do not pay it. The likely fix is in Hermes' client (it sends `didSave`
  after the write, not before the baseline wait) or in the server, not in a
  managed patch; it is noted for the next runtime bump.
- A cold rust-analyzer returns no diagnostics for the first edit while it
  loads the workspace; the following edits are right.
- Go is coded and unit-tested, not measured: Go is not installed on the
  machine this was built on.
- Windows gets the environment but no TypeScript launcher (it is a shell
  script) and no jail.
- The Code surface does not show the diagnostics yet: the matrix row stays
  `partial` until the tool rows of C2.1 display them.

## Alternatives rejected

- **Make `~/.npm` and `~/.cargo/registry` writable to the jail.** The
  extracted crate sources there are what the person's own unjailed builds
  compile; a run could rewrite them and escape the jail through the next
  `cargo build`.
- **Preinstall outside the jail into the Hermes home.** The home is writable
  from inside a run, so an unjailed npm writing there follows whatever
  symlinks a run planted; and on the machine this was built on, the
  person's own `node` is a symlink into the runtime's home, so an unjailed
  install would have executed a file a run can rewrite. The background install
  under the runtime's own profile gives the same head start with no new
  write outside the jail.
- **`hermes lsp install` from the app.** Same problem: the Hermes CLI reads
  the home's config and plugins, which a run can write, outside the jail.
- **Put the preinstalled servers' `node_modules/.bin` on `PATH`.** It would
  shadow the person's `tsc` and `pyright` in every terminal command; the
  `lsp.servers.<id>.command` overrides reach only Hermes' LSP layer.
- **Download rust-analyzer.** Not ours to install on a person's machine;
  without it, Rust diagnostics are off and said so in the log.
- **Keep `./target` in the project.** A plan run could not build, and a
  run's build would contend with the person's editor for the same lock.

## Addendum 2026-10-24: what the app runs outside the jail

The app runs exactly two programs of the person's outside the runtime's
jail: the login-shell probe, itself confined by a profile that refuses every
write, and `rustup which rust-analyzer`, taken only from `~/.cargo/bin` (whose
writes the jail refuses by name), `$CARGO_HOME/bin` or a system prefix, never
from the runtime's `PATH`, which holds folders the jail can write. Every other
program, language servers and their installs included, runs in the jail.
Cargo targets in the runtime's home are bounded: three folders, fourteen days
unused.

## Addendum 2026-10-24: the tree-sitter veto and the structural tools

The second half of lot C1.3 (the veto) and lot C1.5's structural tools
(`structural_search`, `structural_rewrite`, `symbols`, `find_symbol`; the
formatter and `run_checks` come with their own lot). Code in
`src-tauri/src/code/structure/`, the plugin's `_veto` in
`src-tauri/src/hermes/subrosa_code.py`, the MCP server in
`src-tauri/src/hermes/subrosa_code_mcp.py`.

1. **Grammars in the app, not in the runtime.** ast-grep (`ast-grep-core`
   and `ast-grep-language` 0.51, MIT) over tree-sitter, with only the
   grammars the tools name: TypeScript and TSX, JavaScript, Rust, Python,
   Go, JSON, CSS, HTML, Bash. The crate's other twenty grammars are features
   left off. Desktop only (the dependency sits under the non-mobile target),
   so the iOS and Android builds carry none of it. Cost, measured on the
   release `subrosa-code` binary (which links the service): about 9 MB
   (12.6 to 22.4 MB, mostly the grammars' parse tables, TypeScript and TSX
   first), detailed in [hermes-code-surface.md](../hermes-code-surface.md),
   "Structural tools". Accepted for a desktop app; Bash (1.4 MB) is the
   first grammar to drop if the weight matters more than the veto there. Parsing is pure computation on text, so running it in the app,
   outside the jail, executes nothing of the project's (unlike the language
   servers of point 5, which stay in the jail).
2. **The veto is a `pre_tool_call` of the `subrosa_code` plugin**, on
   `write_file` and `patch` only. The plugin computes what the call would
   leave with the runtime's own functions (the file as the runtime reads it,
   `fuzzy_find_and_replace` for a replacement, the strategy simulation of a
   V4A patch, its added, moved and deleted files included, and the line
   endings the runtime writes) and sends the before and after of each file
   to `POST /structure/parse`. An edit is refused when the language is
   known, the result does not parse, and the file parsed before: a file
   already broken is never refused, so a gap in a grammar that the file
   already hits cannot block work on it. The message gives the file, the
   line and column of the first `ERROR` or `MISSING` node, the expected
   token for a missing one, and the numbered lines around it with a caret.
   A **new** file gives no such proof that the grammar knows its code, so
   it is refused once and the identical edit sent again is written (the
   message says so); a file that parsed before has no such escape. Unknown
   language, an existing file the runtime does not read as text (binary,
   over 1 MB), a call the runtime will refuse anyway, or a service that does
   not answer in 5 s: the edit passes, and the runtime's log says so once a
   minute (fail open, like the timeline). **JSONC is not held to JSON**:
   `tsconfig*.json`, `jsconfig*.json`, anything under `.vscode/` or
   `.devcontainer/`, and a JSON file that used comments or trailing commas
   before the edit are not vetoed (`.jsonc` has no grammar here and always
   passes). `tests/code_structure.rs` holds the plugin's prediction to the
   runtime's real write on a corpus (both backends, installed runtime and
   vendored source).
3. **Measured: few milliseconds, no false refusal on this repository.**
   - Cost, on 200 real files (`scripts/code-eval/veto_latency.py`, through
     the plugin's hook as the runtime calls it, release build): an edit
     that parses p50 1.0 to 1.7 ms, p95 4.5 to 8.1 ms; one that breaks its
     file (two parses) p50 1.6 to 3.0 ms, p95 8.1 to 14.4 ms.
   - Precision (`the_veto_precision_on_committed_edits`): every file
     changed by the last 200 non-merge commits, replayed as an edit from
     before to after. The first run refused 1 of 1,481 edits of existing
     files and 11 of 461 new files, all for one cause: the pinned
     TypeScript grammar does not parse `typeof import("x")` inside type
     arguments (`original<typeof import("./m")>()`, every `vi.mock` that
     keeps the real module). Since `parse::masked_type_imports` reads that
     `import(...)` as an identifier of the same length, the replay refuses
     **0 of 1,481 edits and 0 of 461 new files** (0 of 1,488 and 0 of 460
     once the repository moved on; 0 of 1,496 and 0 of 460 after the
     fourth audit). The masking takes only an `import(...)` on one line
     whose one argument is a whole string literal, and it is kept only
     when the file's first error falls in such a type query (from its
     `typeof` to the token after its `)`, `parse::masks`) and that
     `typeof` is code: not text in a string, a template, a comment, a
     regular expression or JSX text, but code again inside a template's
     `${...}`. Otherwise the file's own first error is reported. Positions
     are taken on the real text at the same byte offset, so a path that is
     not ASCII does not move the column. Refused: `typeof import("x" +)`,
     `const s = "typeof import("x")";`, `const s = 'typeof import(' + x')';`;
     not refused: `` `${f<typeof import("x")>()}` ``.
4. **The structural tools are an MCP server of the app** (`subrosa_code`,
   standard library Python in the runtime's interpreter, like the other
   built-in servers), a thin client of the code service, registered in the
   app's `config.yaml` beside the studio server and in the CLI's. Its access
   is **bound to one folder by a ticket**: the app hands each agent runtime
   it spawns with a working folder a ticket for that folder
   (`SUBROSA_CODE_MCP_TICKET`, with `SUBROSA_CODE_MCP_URL`), Hermes passes it
   to the server through the `${...}` placeholders of its entry (the
   runtime's `_interpolate_env_vars`), and the server trades it
   (`POST /structure/claim`) for a token it keeps in memory. A server the
   runtime starts again claims again; **the last claim wins** and the token
   the earlier claim bought is revoked (a server whose token was revoked
   claims once more). The 64 most recent tickets are kept. No request names
   a folder. A runtime with no working folder (the app's default workspace,
   a routine) gets no ticket and its server offers no tool; the routines'
   toolsets leave the server out. A claim is tried three times, the wait
   growing (0.2 s, then 0.4 s), before the server gives up. A ticket can be
   read by the agent's own commands and, with `ps eww`, by another
   runtime's: claiming it gives the tools on that runtime's folder, which
   read nothing the jail does not let a runtime read already (reads are open
   in the jail, credential files are refused by the service too), and write
   only inside the open step of a `structural_rewrite_apply` call that asked
   for that very rewrite, opened by the plugin of the run's own runtime
   (point 6): a claim alone writes nothing.
5. **Every byte the service reads or writes in the folder goes through
   descriptors** (`walk::Folder` over `code::confined`, since it runs
   outside the jail in a folder the agent can rewrite at any moment): the
   folder is opened once, every folder below it from its parent with
   `O_DIRECTORY | O_NOFOLLOW`, every file read with `O_NOFOLLOW` and a size
   bound, every replacement created with `O_CREAT | O_EXCL | O_NOFOLLOW`
   beside its file and moved with `renameat`, all relative to the parent's
   descriptor. Nothing is reached again by a path: a link swapped in at any
   moment is skipped when listing and refused when reading or writing
   (tested by a process that swaps a folder for a link in a loop during
   searches, previews and applies). Never `.git`, never a credential file
   (`path_confinement::is_sensitive_path`). The walk reads the folder's
   `.gitignore` files through the same descriptors, plus
   `.git/info/exclude` and the person's global ignore file, even outside a
   repository; `symbols` refuses an ignored file. **Bounds:** files over
   1 MB skipped; one request's walk and parses share a 20 s deadline,
   checked file by file; one walking request at a time per folder (the next
   one is refused with a message to send it again); previews waiting to be
   applied keep 64 MiB of content at most, all together (beyond, refused
   with a message to narrow `path_glob`). The walk keeps names, not open
   folders, and opens each folder again from the root when its turn comes,
   so it holds a few descriptors however wide the folder is; an apply holds
   one per folder it writes to, shared by that folder's files; a folder
   that cannot be opened or read (a link swapped in, too many files open)
   marks the answer `truncated`, never skipped in silence; and the app and
   the CLI raise their soft limit on open files to 10,240 (or the hard
   limit) at start, desktop only. **Two ports, each bounded from `accept`
   on:** the runtime plugins' port (their tokens only: a step's beginning
   and end, a turn's end, the veto; 16 connections) and the structural
   tools' port (folder tokens and ticket claims; 24 connections, of which 4
   at most for claims, a claim beyond them answered 503 at once and tried
   again by the MCP server). A place is taken before `accept`, so a
   connection past the bound waits in the kernel's backlog and the process
   holds no descriptor for it; a connection has 2 s from `accept` to send
   its headers; its token is checked on them, before any body is read
   (4 MiB with a token, 4 KiB for a claim). A flood of the tools' port
   (measured: 2,000 silent connections) never delays a plugin, which keeps
   its own port. **A limit, said:** the plugins' port is found by any
   process of the person (`lsof`, a scan), and it is shared by the
   runtimes; the agent can flood it from a command it runs. A plugin waits
   30 s for a beginning, 5 s for an end and 2 s for a turn's end: under a
   flood it is the beginning that gets through and the end that is lost.
   So a window closed any other way than by its end (its turn ended, its
   runtime went, or it lived past the window limit of one hour) makes every
   file it holds uncertain, the files the call names included: what the
   person wrote while the end was lost cannot be told from the call's
   writes, and an uncertain file is kept by a rewind unless asked
   (`RunTimeline::end_locked`, `received`; tested with a real flood of the
   port and the plugin's real delays: the person's edit of the named file
   survives the rewind). Only an end received makes the named files
   certain. A beginning lost while its end arrives makes the call's
   changes uncertain too (`end_unfollowed`). The window limit stays one
   hour: the plugin has no heartbeat and a tool can run that long, and the
   rule above already keeps a rewind from undoing anything wrongly. During
   such a flood the edit veto fails open too: its parse request waits 5 s,
   then the edit runs unchecked, said in the runtime's log.
   **Hard links:** a hard link the jail made in the folder to a file
   outside would hand that file to the service. Under the app's real
   Seatbelt profile the jail cannot make one, neither to a file of the
   person's outside every grant nor to a system file (`ln` is refused,
   `the_jail_cannot_hard_link_a_file_from_outside_into_the_folder`, run on
   macOS); a link to a file in a write root (the runtime's home, the
   temporary folders) only reaches what the jail can already write. In Full
   mode there is no jail to escape. So the service does not refuse files
   with several links: a package manager's hard-linked store stays readable.
6. **A rewrite is proposed, then applied, never both at once.**
   `structural_rewrite` writes nothing: it returns a diff, the files and an
   id, and keeps what it would write with a digest of what it read.
   `structural_rewrite_apply(id)` is accepted only **inside the open step of
   the call that asked for that rewrite**: the plugin frames the call and
   sends, with its beginning, the `id` it found in the call's arguments;
   the service opens a window for that `id` only when the call's session is
   followed by a code run and the beginning carries the token of the
   runtime spawn that serves the run (each plugin token is tied to its own
   spawn, named by `SUBROSA_CODE_SPAWN`, and to that spawn's working
   folder, `service::bind_spawn_folder`; a run is served by the spawn of
   its first beginning until that runtime is gone (the app records each
   spawn's process as it spawns it, `child.id()` and its start time, so a
   pid the system gives again to another process is not taken for it; the
   calls closed as orphans free the run), and a beginning, an end
   or a turn's end from another spawn is refused, even on the same folder:
   the window opens only from the plugin of the run's own runtime;
   `structure::open_apply`), and the apply takes
   that window (it serves once), checks the run follows this folder, and
   writes while the call is open, under that run's lock
   (`RunTimeline::while_call_open`: a rewind, a beginning or an end waits).
   So a chat outside Code mode, a plan run, another session of the same
   runtime, another runtime of the same folder, or the same rewrite replayed
   by another token while another call is open, are all refused (the
   preview stays), and each rewrite lands in the step of its own call, in
   the run of that call. It is also refused when a file changed since the
   preview, or would stop parsing where it parsed before.
   **All or nothing, except where said below:** every replacement is first
   written beside
   its file (a failure there writes nothing, the replacements are removed);
   then every file is read again and compared with the preview (a change
   writes nothing); then the replacements are renamed into place one by
   one, and a rename that fails puts back the files already renamed, each
   through the same descriptors. The exceptions: an abrupt
   stop of the app between two renames leaves part of the rewrite applied
   (the call's step shows which files, a rewind undoes them); a file that
   cannot be put back after a failed rename is named in the error; and a
   process the run left in the background (whose writes the plugin does not
   frame) that writes a file between its comparison and its rename has
   that write replaced: the window is the time of the renames, a few
   milliseconds, and the step records the file as changed by the call.

**How the plugin gets its token** (ADR-0124 handed it in a file): on
unix, through a pipe the app creates when it starts `hermes dashboard`,
the coordinates written into it before the spawn, its read end inherited
by the runtime (its close-on-exec flag cleared between fork and exec, the
number in `SUBROSA_CODE_COORDS_FD`, which is no secret). The plugin reads
it at load and closes it. No file holds a token, `ps eww` shows none, and
the commands the runtime starts never hold the descriptor: Python's
`subprocess` closes every inherited descriptor by default and Hermes never
asks otherwise (checked in the pinned source: no `close_fds=False`, no
`pass_fds`), tested both for a command started before the plugin loads and
after. The app keeps its copy of the read end a minute, then closes it.
Windows has no such inheritance through this launcher: there the file of
ADR-0124 stays, with its race. On macOS, `pipe` and the close-on-exec
flag are two calls (no `pipe2`, the same window std's own pipes have): a
child another thread of the app forks between them inherits both ends; it
could read the line only before its own exec, which no child of the app
does, and the plugin reads one line, so a write end held open that way
never blocks it. The app closes its copy of the read end as soon as the
spawn returns (`service::spawned`).

**The structural MCP server's ticket rides the runtime's environment, and
that is what it is, said exactly.** Hermes hands it to the server through
`${...}` when it starts it, so it is in the dashboard's initial
environment: a `ps eww` of the runtime by any process of the person shows
it, and whatever the dashboard starts before the first tool call inherits
it (an `on_session_start` hook, a `hermes <action>` it spawns). The plugin
drops it from the runtime's environment at the first tool call, so the
commands the agent runs from then on do not find it there; that narrows
the exposure, it does not close it. What a holder of the ticket gets: a
folder token for that runtime's folder (the server's own token is revoked
and the server claims again: the tools can be taken from it, a nuisance),
reads of that folder the jail already allows, previews, and no write: an
apply is written only inside the open step of the `structural_rewrite_apply`
call that names that rewrite, opened by the plugin of the run's own spawn,
so a holder could only apply, during that step, the very rewrite the agent
asked for. Gravity: low; kept rather than replaced by a file the app writes
and the server deletes (which would bring back the confined write into the
runtime's home and the race the plugin's pipe removed, for the same
outcome). A side effect, said: after the first tool call the variable is
gone from the runtime's environment, so a server the runtime starts again
(a reconnect, `/reload-mcp`) gets the literal placeholder and offers no
tool until the runtime is spawned again.

What the tools are called by the runtime: `mcp__subrosa_code__<tool>`.
Every one of them but `structural_rewrite_apply` writes nothing: those four
are in the plugin's `UNFRAMED_TOOLS`, the apply stays framed.

**Rejected:**

- **A tree-sitter in the runtime's Python** (`tree_sitter` and grammar
  wheels in the venv): a second set of grammars to install and pin beside
  the app's, the managed install grows, and the MCP server would still need
  the app for its confinement and its timeline step.
- **The MCP server writing the files itself, in the jail.** The jail would
  confine it for free, but the person's review and the run's budget would
  not see a preview step, and the descriptor-confined writer gives the app
  the same safety; kept as the fallback if the app-side writer proves
  wrong.
- **A token in a file for the MCP server**, like the provider proxy's
  coordinates: a file the agent can read is a token the agent can use, in
  any folder the file names.
- **A ticket that works once.** A server the runtime restarts would lose
  its tools for the runtime's life; with writes bound to an open step of a
  code run of the folder, a second claim buys nothing a jailed runtime
  could not do already.
- **Refusing a new file forever.** A grammar gap would then block a file
  the agent cannot write any other way but the shell, which the code notes
  forbid; once is enough to make the model look at its code.
