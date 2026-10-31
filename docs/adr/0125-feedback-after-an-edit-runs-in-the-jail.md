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

## Addendum 2026-10-24: the formatter after an edit, and the project's checks

Lots C1.3 (formatter) and C1.5 (`run_checks`).

1. **Detection is the app's, running is the jail's.** `code::checks`
   (`src-tauri/src/code/checks/`) reads the run's working folder, bounded
   files only, and never runs anything: package.json scripts `test`, `lint`,
   `check` and `typecheck` run by the package manager the `packageManager`
   field or the lockfile names (pnpm, bun, yarn, npm), Makefile targets
   `test`, `check` and `verify`, `cargo test` and `cargo clippy`, pytest when
   it is configured (through uv, the project's `.venv`, or `python3`), and
   `go test ./...`. Formatters are chosen per file from the file's folder up
   to the root, only when the project configures them: biome (a
   `biome.json`), prettier (a config or a dependency), rustfmt (a Cargo
   package, the manifest's edition), ruff (`ruff.toml` or `[tool.ruff]`),
   gofmt (a `go.mod`), shfmt (named by the Makefile, package.json,
   pre-commit, `.editorconfig`, lefthook or justfile). The code service
   answers `/checks/detect` and `/checks/format` for a session a run follows,
   and only for files inside its folder once every link is resolved.
2. **The formatter runs in the plugin, inside the call's window.** After a
   `write_file` or `patch` that succeeded, the `subrosa_code` plugin asks
   `/checks/format` for the files the call changed and runs the plan in the
   runtime process (the jail), with the environment Hermes gives a terminal
   command, 5 s for the whole call, the process group killed past it. The
   project's own binary (`node_modules/.bin`, `.venv/bin`) is preferred;
   a formatter that is not installed is skipped and only logged. rustfmt
   reads the file on standard input and its output replaces the file, so the
   modules the file declares are not rewritten with it. The result gains
   `formatter`, `format` (`formatted by biome`, with "read it again" when
   the file changed) and, on failure, `formatter_error` and
   `formatter failed: ...`; the edit is never undone by a failure. The code
   event carries `formatter` and the new optional `formatter_error`.
3. **Why the middleware and not `transform_tool_result`.** In the pinned
   runtime, a call the agent loop runs one at a time is wrapped once, by
   `handle_function_call`, and `transform_tool_result` runs after that
   wrapper returned, so after the plugin's `/step/end`: a write there would
   fall outside the call's step (the next step, or a change by hand). A call
   of a parallel batch is wrapped twice (the agent loop, then the
   dispatcher), and `transform_tool_result` runs between the two ends. The
   formatter therefore runs in the `tool_execution` middleware, in whichever
   frame of the call returns first (the only one, or the inner one), before
   the call's end in both shapes; its result is the call's result, so no
   `transform_tool_result` hook is needed. Tested both ways against the real
   service (`checks/plugin_tests.rs`) and through the pinned runtime's own
   `handle_function_call`.
4. **The diagnostics come before the formatter.** Hermes computes the lint
   and language-server diagnostics inside `write_file` and `patch`, before
   the call returns; the formatter can only run after. The diagnostics
   describe the text as the model wrote it, and their line numbers may move
   when the formatter reflows the file. Changing the order would need a
   managed patch; it is not worth one while formatters do not change what a
   file means.
5. **`run_checks` is an MCP tool whose command the plugin resolves.** The
   `subrosa_checks` server (`hermes/subrosa_checks_mcp.py`, registered by the
   app beside its built-in servers and by the code CLI as its one server; the
   runtime names the tool `mcp__subrosa_checks__run_checks`) holds no token
   and detects nothing. The plugin's `tool_request` middleware asks
   `/checks/detect` and writes the answer into the call's arguments
   (`_subrosa_checks`, replacing whatever the model sent), the command the
   model named resolved to one detected check. Its `pre_tool_call` refuses
   arguments that are not exactly what it resolved for that call and sends a
   run to the runtime's approval with `rule_key: subrosa_checks:<fingerprint>`.
   The fingerprint covers the folder, the command and its definition (the
   script's text, the target's recipe), so a check whose definition changed
   asks again. The server runs the resolved command in the folder's root, its
   output cut to its head and its tail, 600 s by default and 1,500 s at most,
   on a thread so the runtime's pings are answered meanwhile. Its entry
   passes the runtime's toolchain variables by reference (`${CARGO_TARGET_DIR}`
   and the others), because the runtime gives an MCP server only `PATH`,
   `HOME` and a few more.
6. **Why not let the server ask the service itself.** Anything the server
   could read to authenticate (a file, its environment), the agent's own
   commands can read too: the jail allows reading. The only thing the model
   cannot reach is the plugin's memory, in the runtime process, and the
   `pre_tool_call` gate every dispatch path calls. The confirmation is as
   strong as that gate; the agent can still run the same command through
   its terminal, which the runtime's own rules govern.
7. **The `always` memory is the runtime's, for now.** "Allow always" lands in
   the runtime's `command_allowlist`, in the `config.yaml` the app rewrites at
   every runtime start: a confirmed check asks again after a restart, and the
   code CLI's `--approvals deny` refuses a check's first run. P3 (the
   project's rules and trust) makes the confirmation durable per folder and
   moves it out of the runtime's config.

## Addendum 2026-10-24: whose code a formatter runs, and what a check's confirmation covers

A review of the addendum above (5.5/10) found the formatter ran the
repository's own code without asking, reformatted whole files an edit only
touched, and that a confirmation neither covered what a check runs nor
survived a restart. The decisions as they now stand:

1. **A formatter that is the repository's code waits for the person.** A
   plan is `toolchain` when its program comes from outside the folder
   (rustfmt, gofmt, and biome, prettier, ruff or shfmt found on the
   runtime's `PATH`) and its configuration is data. It is `project` when
   its program is in the folder (`node_modules/.bin`, `.venv/bin`) or its
   configuration is code (`prettier.config.*`, `.prettierrc.{js,cjs,mjs,ts}`,
   a `.prettierrc` naming `plugins`, a `prettier` key in package.json that
   names a shared config package or plugins, a biome configuration with
   `plugins`). A project formatter does not run until the person confirmed
   its `run_checks` entry (`format:<name>`, or `format:<name>:<folder>` in
   a workspace package): running the entry only prints the formatter's
   version, and its approval (`rule_key: subrosa_format:<fingerprint>`, the
   fingerprint over the program's path, its configuration files and the
   lockfile) lets that fingerprint format edits. Until then the edit's
   result says, in one line, `formatter prettier (project code) not run
   until you confirm it: run_checks("format:prettier")`. The plugin never
   puts a directive on `write_file` or `patch`: the first directive of
   `pre_tool_call` wins, and an approval there would hide a veto.
2. **An edit never brings a reformatting with it.** Every plan reads the
   file on standard input and writes the result on standard output (biome
   `--stdin-file-path`, prettier `--stdin-filepath`, ruff `--stdin-filename`,
   rustfmt, gofmt, shfmt `--filename`). The plugin keeps each edited file's
   content from before the call; it writes the formatter's output only when
   the file is new, or when the formatter left the content from before
   unchanged (the file was already formatted with it). Otherwise the edit
   stays as written and the result says so. Ruff never formats a project
   that configures black. The 5 s budget covers everything: the question to
   the service, the run on the content from before and the run on the
   content after.
3. **What a check's fingerprint covers.** A package.json script: the whole
   `scripts` object, `packageManager` and `.npmrc`. A Makefile target: the
   whole Makefile and every file it includes by a plain relative name. Cargo:
   `Cargo.toml`, `Cargo.lock` and `build.rs` of the root and of each
   workspace member (a trailing `/*` read one level). pytest: its
   configuration file and the root's `conftest.py`. Go: `go.mod` and
   `go.sum`. It does not cover the code the command then runs (the tests,
   the sources, what a script imports): confirming a check confirms the
   command, not the project.
4. **Detection reads nothing through a link.** A project file is read only
   when its folder is its own resolved path and the file itself opens with
   `O_NOFOLLOW` (and without waiting on a pipe). pytest without a
   configuration is detected by `test_*.py` or `*_test.py` at the root, in
   `tests/` or `test/`. A file's formatter runs from its package (the
   nearest folder with a package.json between the file and the root), with
   the configuration and the program found above it in a workspace.
5. **The server's life.** The `subrosa_checks` server runs only the shapes
   detection produces (`<pm> run <script>`, `make <target>`, `cargo
   test|clippy`, pytest, `go test ./...`, `<formatter> --version`), with
   `CI=1` and no standard input; it reads a check's output as it comes and
   keeps only its head and its tail; `notifications/cancelled`, the end of
   its input and a signal stop every running check's process group (asked,
   then killed, waits bounded). It offers its tool only to a runtime with a
   working folder: `toolchain::apply_runtime_env` sets
   `SUBROSA_CODE_FOLDER` when one is granted (the app's) and always for the
   code CLI, and the MCP entry passes it through.
6. **"Always" lasts.** When the app rewrites the runtime's `config.yaml`, it
   keeps the `command_allowlist` entries `plugin_rule:subrosa_checks:<16 hex>`
   and `plugin_rule:subrosa_format:<16 hex>` of the file it replaces
   (`code::checks::approvals`), and nothing else of it. The file is in the
   runtime's home, which a run can write: an entry a run planted there is
   kept like one the person gave, and allows nothing the run cannot do with
   its terminal. P3 (the project's rules and trust) moves these
   confirmations to a store the app owns and makes them one trust decision
   per folder.
7. **What the person reads.** The plugin's approval description is a short
   code followed by the details (`subrosa-check-approval {...}`); the app
   turns it into a sentence of its catalogs (`src/lib/code/check-approval.ts`).
8. **Unattended runs.** The code CLI's `--approvals checks` answers `once` to
   the rules above and `deny` to everything else; the bench uses it
   (ADR-0122 addendum). Under `deny`, a refused check is the one refusal the
   code notes let the agent work around: it runs the same command with its
   terminal.

## Addendum 2026-10-24: the runtime's authorizations are the app's to write

A second review (7.5/10) asked whether a run could grant itself what the
person never granted. It could, and it is now closed.

1. **The trial (F2), free, on the pinned runtime and the real profile**
   (`hermes_bridge/toolchain_jail_tests.rs`,
   `a_run_cannot_plant_an_authorization_for_the_next_session`, ignored by
   default because it needs the installed runtime). A process under the
   app's profile wrote, before this change: an allowlist entry `"*"` in
   `config.yaml`, a `config.yaml` with `approvals.mode: off`, `HERMES_YOLO_MODE=1`
   in `.env`, the guard's ledger and a plugin. Each write succeeded. The
   runtime's own approval code, loaded the way a new session loads it (the
   `.env` read at start, `load_permanent_allowlist`, a gateway context), was
   then asked about `rm -rf ./build`, which it classifies as dangerous. Each
   of the three planted sources alone made it answer "approved" without
   asking (`"*"` matches every command without a shell operator in
   `_command_matches_permanent_allowlist`; `approvals.mode` is read live, by
   mtime, so within the same session too; `HERMES_YOLO_MODE` is frozen at
   import, so at the next start). Answer: yes.
2. **The fix.** The profile ends on a deny of the runtime's sources of
   authorizations, after every grant (the last matching rule wins):
   `config.yaml` and its atomic temps (`.config_*`), `.env` and its temps
   (`.env_*`), the guard's ledger (`subrosa-guard.json`, which decides
   connector rules) and the `plugins` folder (code the runtime loads). The
   app writes all of them itself, from outside the jail, before each spawn.
   With the deny, the same trial shows every write refused and the command
   still asking.
3. **What it costs, measured** (`the_runtime_lives_with_its_authorizations_read_only`,
   ignored): the dashboard starts and answers under the profile. An
   in-session `save_config` is refused with a `PermissionError`: an admin
   mutation sent to a sandboxed runtime (`config.set` for skill setup, skill
   taps and bundles, `mcp.add`, `config.delete`) now fails instead of being
   kept until the app's next config rewrite, and a secret captured for a
   skill cannot be saved to `.env`. A person's "always" on a command the
   runtime classifies as dangerous still holds for the runtime's life: the
   runtime swallows the failed save (`save_permanent_allowlist` logs a
   warning) and keeps it in memory. The approval card now says so ("until
   the agent restarts"); it no longer promises future sessions. Routing
   admin mutations and secret capture through the app, which can write
   these files, is a follow-up (they work in Full mode, unjailed).
4. **The person's "always" on a check lives in the app's registry**
   (`code::checks::trust`, `code-trust.json` in the app's data folder, beside
   the runtime's home and outside the jail). The app's window relays the
   person's answer to the runtime itself; on "always" for a
   `plugin_rule:subrosa_checks:` or `plugin_rule:subrosa_format:` rule (16
   hex digits), it calls `code_trust_confirm`. The code service marks each
   detected check and project formatter `confirmed` from that file; the
   plugin then asks nothing and the formatter runs. The plugin never reads
   the runtime's allowlist (`is_approved`), and the app no longer carries
   anything of the old `config.yaml` over (the first addendum's
   `approvals.rs` is gone): an entry planted in the runtime's config grants
   nothing. The code CLI's `--approvals checks` answers once per call and
   writes nothing.
5. **A refusal is the person's, a policy's refusal is not offered.** Under
   the code CLI's `--approvals deny`, the run is not offered `run_checks` (its
   server gets no working folder). Elsewhere, a check the person refuses is
   an answer: the code notes and the tool say not to run that command
   another way and to ask the person instead.
6. **Smaller rules.** A prettier configuration is data only as plain JSON
   without plugins (`.prettierrc` that parses as JSON, `.prettierrc.json`,
   an object under package.json `prettier`); YAML, TOML, JSON5 and strings
   are counted as the project's code. A Rust toolchain pinned by `path`
   runs the folder's own binaries: rustfmt is not run. Prettier gets the
   nearest `.prettierignore` and `.gitignore` by `--ignore-path`, so a
   workspace root's apply to its packages. The 5 s budget is strict: a
   reserve stops a formatter that outlives it. The checks server stops a
   check's whole group even when its leader exits first, and a cancellation
   that arrives before the check starts means it never does. The person
   reads where a check comes from in their language (`origin`).

## Addendum 2026-10-25: a refusal is held by code, a confirmation is checked

Third review (6/10). The jail's remaining holes in `$HERMES_HOME` are another
lot's (ADR-0140).

1. **A person's refusal is held by the plugin.** When a check the gate sent
   to the person comes back blocked (`post_tool_call`, status `blocked`), the
   plugin keeps its command line and its equivalents for the session
   (`pnpm run test` is also `npm test`, `yarn test`, `bun run test`...;
   `make X` is also `gmake X`; pytest and cargo likewise). Its
   `pre_tool_call` then blocks a `terminal` command any simple command of
   which (split on `&&`, `||`, `;`, `|`, leading `VAR=value` dropped) is one
   of them, or starts with one, and tells the model to ask the person.
2. **The app checks what it keeps.** `code_trust_confirm` takes the card the
   person saw (the folder, the kind, the id, the command, the fingerprint,
   from the request's details) besides the runtime's rule. It keeps the rule
   only if it is the card's, and if a fresh detection of the folder finds
   that check or project formatter with that id, that command and that
   fingerprint: a rule the runtime made up, or a card that no longer matches
   the folder, keeps nothing. The window keys pending approvals by session
   and request, and says when keeping failed.
3. **The card shows what a Make target runs:** its rule line and recipe, at
   most eight lines and 600 characters.
4. **A JSON prettier configuration is data only** without a `plugins` key at
   any depth (`overrides[].options` included) and without a `parser` that
   names a file.
5. **rust-toolchain is read as TOML:** a `path` under `toolchain` in any form
   (table, inline table, dotted key; or, unparsable, the word itself) makes
   rustfmt the project's code, confirmed through its `format:rustfmt` entry
   (`rustfmt --version`).
6. "Always" on any other approval says what it means in the session's mode:
   until the agent restarts, and, in Full mode, in every session until then
   (both runtimes read the config the Full one writes).

## Addendum 2026-10-26: what holding a refusal is, and is not

Fourth review (7/10).

1. **Holding a person's refusal stops the naive rerun of the same command;
   it is not a barrier; the jail is the boundary.** `sh -c`, `eval`, a
   script, `npx`, `execute_code` and other spellings get past it, and
   chasing them is not the goal: the agent is told the person said no, and
   the jail bounds whatever it does anyway. Within that scope: the line is
   split on shell operators outside quotes (`shlex`), so a quoted `;` or `|`
   is never a command; the refusal is tied to the check's folder (a `cd`
   elsewhere, or a terminal `workdir` elsewhere, is not blocked); it is
   recorded only for a refusal by the person (the runtime's "denied by user"
   or "User denied"), never for a timeout, a gate that failed or found no
   one, or a guardrail; and it holds for the delegation tree (keyed by the
   root of the session's lineage, so delegated children and siblings share
   it).
2. **A toolchain file fails closed.** The nearest `rust-toolchain(.toml)`
   decides, as for rustup; one that cannot be read (a link, which rustup
   follows; over 1 MiB; not a plain file) or proven to name no `path` (TOML
   that does not parse, other than the legacy one-line channel) makes
   rustfmt the project's code, to confirm.
3. **The Make card says what it does not show.** It shows the target's rule
   and recipe and its direct prerequisites' when the Makefile defines them,
   bounded, and says when included rules or prerequisites defined elsewhere
   are not shown.
4. **The Full-mode note finds the mode by the stored session**: a card
   carries the runtime's session id, the mode is recorded under the stored
   one, and the window keeps the correspondence.
5. **The parity matrix** gains the row for the project's tests and lint run
   on request, confirmed once per folder: `partial` until the Code surface
   shows it (C2.1) and the bench measures it.

## Addendum 2026-10-31: a Make card is an excerpt

Fifth review (7.5/10).

1. **A Make target's card is always an excerpt.** Make reads the whole
   Makefile: a later rule for the same target wins, `target::` rules all
   run, prerequisites go deeper than one level, `X := $(shell ...)` runs at
   load, `SHELL`, `.SHELLFLAGS`, `MAKEFLAGS`, `export BASH_ENV`, `load`,
   `$(eval ...)` and `.RECIPEPREFIX` change what runs. The card keeps
   showing the target's rule and its direct prerequisites', and always says
   that Make can run more than this excerpt (the whole Makefile, its
   variables, its included rules). The fingerprint already covers the whole
   Makefile and its includes; an `include` or a `load` after any blank
   (Make accepts a tab) is now read.
2. **The refusal's command lines are split on new lines first** (outside
   quotes), then by `shlex` per line: `echo start` then `make verify` on two
   lines are two commands.
3. **The refusal starts from the terminal's own folder**, which the runtime
   keeps between calls (`tools.terminal_tool.get_session_cwd`, by task):
   `make verify` in a subfolder is not blocked, `cd proj && make verify`
   from the parent is. A refusal with no folder to tie it to is not kept.

## Addendum 2026-10-31: every rule of a Make target, and what the fingerprint reads

Sixth review (9/10). The bench measurement remains the P1 gate's.

1. **A Make card shows every rule of the target, in order**, the recipe Make
   runs marked with `> ` when there are several (the last single-colon
   recipe; every `target::` rule), a `target: VAR = value` line shown and
   never counted as a recipe, then the direct prerequisites' rules; at most
   twelve lines. With no recipe to show, the card does not speak of an
   excerpt: it says what Make runs is decided by the whole Makefile.
2. **What a Makefile check's fingerprint reads, exactly:** the whole
   Makefile; each file an `include`, `-include`, `sinclude` or `load` names,
   directive lines joined across `\` continuations, a plain name read inside
   the folder, `$(wildcard ...)` and plain `*`/`?` patterns matched in the
   folder (one directory level in the pattern, `*` included); and, when a
   name cannot be resolved (another variable or function), every `*.mk` at
   the root and one level down. It does not read files a variable names
   outside these, nor what recipes then run.
3. **A refusal's command lines:** a line ending in `\` goes on with the next
   before the split, and a here-document's body (`<<EOF ... EOF`, `<<-`) is
   text, never commands.

## Addendum 2026-11-01: what Make runs is never cut, and what cannot be followed is never kept

A security review of the sixth pass found three medium defects.

1. **A here-document is found only where the shell sees one.** The
   character scanner that splits a refusal's command lines recognises `<<`
   outside quotes only, never `<<<` (a here-string) nor inside `$(( ))` or
   `(( ))` (a shift). And its body is commands, not text, when its line
   runs a shell (`bash <<EOF`, `cat <<EOF | sh`, `<<EOF sh`, `zsh -s`,
   `eval`, `source`): a shell is found as a command's first word, past
   assignments, redirections and `sudo`/`env`/`exec`-like wrappers, by
   base name. Holding a refusal remains a stop to the naive rerun, not a
   barrier (addendum 2026-10-26).
2. **An include the fingerprint cannot follow in full marks the check
   unresolved:** a variable or function, a name out of the folder
   (absolute, `~`, `..`), a `[...]` class, a joker in a directory other
   than one whole `*` level, more files than it reads. Such a check is
   confirmed each time (or for the session), never for good: it is never
   marked confirmed whatever the app's registry holds, the app refuses to
   keep an "always" for it, the window offers no "Always" button, and the
   card says why. Widening the fingerprint to the `*.mk` candidates stays,
   but it is no longer what the safety rests on: a file outside the folder
   cannot be covered by any candidate.
3. **The recipe Make runs is never cut for room.** Its lines go on the card
   first; earlier rules and prerequisites fill what room is left of the
   twelve lines and 600 characters, in order, a `...` line for each run of
   lines left out. When the recipe Make runs does not fit by itself, the
   card shows what fits of it, says it is cut, and the check is treated as
   unresolved: confirmed each time, never for good.
