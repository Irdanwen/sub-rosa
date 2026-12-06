---
status: accepted
date: 2026-07-01
---

# Embed the pinned Hermes runtime as sandboxed child processes

June's agent/chat brain is the upstream **Hermes** runtime (Nous Research),
**embedded** and driven rather than reimplemented. `src-tauri/src/hermes_bridge.rs`
spawns Hermes as **child processes under a macOS Seatbelt write-jail**, pinned to
a specific commit and **SHA-verified** on download, and talks to it over
**JSON-RPC on a WebSocket gateway**. June overrides the runtime's persona at
prompt-build time with an injected `SOUL.md` and presents to users as June,
never as Hermes.

## Why

- Reuse a capable, maintained agent runtime (sessions, tools, MCP, scheduling)
  instead of building and maintaining a bespoke chat engine.
- The **sandbox** contains what the agent can write on the user's device; the
  default runtime mode is `sandboxed`, and `unrestricted` is an explicit
  per-session opt-in (`JUNE_HERMES_DISABLE_SANDBOX` is a dev escape hatch only).
- **Pinning + verification** make the dependency reproducible and tamper-evident.

## Trade-off

- The entire subsystem depends on **Hermes' wire protocol**. Every pin bump can
  silently break a feature June relies on, so a **compatibility matrix**
  (`src/lib/hermes-control-plane/compatibility/matrix.ts`,
  `PINNED_HERMES_VERSION`) plus the **upgrade checklist**
  ([docs/hermes-upgrade-checklist.md](../hermes-upgrade-checklist.md)) gate every
  bump behind fixture replay + a live smoke test before the matrix flips a
  feature back to `supported`.

## Consequences

- June keeps **two runtimes keyed by write-mode** (one gateway per mode) so an
  unrestricted session can't un-sandbox other sessions' follow-ups.
- All admin/dashboard traffic (skills, MCP, toolsets, env) must route through the
  Rust **`hermes_admin_request`** proxy — the webview is cross-origin to the
  Hermes dashboard and must never hold the dashboard token.
- Event handling is a **total classifier** (`classifyHermesEvent` always returns
  one `JuneHermesEvent`; unknown frames surface as `unsupported`, never vanish),
  so a runtime upgrade that adds events is visible rather than silently dropped.
- See [docs/hermes-architecture.md](../hermes-architecture.md) for the full
  bridge / gateway / control-plane layering.

## Addendum 2026-10-25: the jail no longer writes its whole home

The write-jail described here granted the runtime's whole home and its
installation. [ADR-0140](0140-the-jail-writes-nothing-read-outside-it.md)
closes both and re-opens only the runtime's working state, because processes
outside the jail (the gateway, the unrestricted runtime, the app) read the
rest with authority; settings changes are now made by the app outside the
jail, and every command names `--profile default`.

## Addendum 2026-12-06: the runtime's interpreter, and who may name the runtime

Since 1.97.4 the app's own scripts (the built-in MCP servers, the settings
changes, the Code tools and checks, the command line's servers) run the
runtime's own interpreter, read from its layout on disk
(`hermes_bridge/interpreter.rs`): the bundle's `python/current`, or the
`python3` beside a venv's `hermes`. A release never falls back to a
`python3` of the `PATH`; it fails closed with `hermes_python_missing`.
Two environment variables could still steer that choice. This addendum
records what each may do in a release, and why.

- **`JUNE_HERMES_PYTHON` is read by debug builds only.** `runtime_python`
  passes `cfg!(debug_assertions)` to `resolve`, and a release reads the
  layout and nothing else. No test can run a release, so the release side is
  held by a source guard (`a_release_never_honours_the_interpreter_override`):
  the one production call of `resolve` passes exactly that, nothing else
  reads the variable, and neither `Cargo.toml` nor `release.yml` turns debug
  assertions back on in a release build. A mutant that passes `true` fails it.
- **`JUNE_HERMES_COMMAND`: the app reads it in a debug build only; the
  command line reads it in every build.**
  - *The app.* Nothing legitimate sets it on a released app: the release
    workflow, the package check and the smoke test never launch the app
    with it (`hermes-smoke.ts` and the QA skill spawn the runtime
    themselves), and the bench (`scripts/code-eval`) and the windowless
    team loop (`subrosa-code team run`) drive the command line, which keeps
    the variable (below); neither sets it today. Honouring it
    would let any process of the person's session that can run
    `launchctl setenv` choose the program the app starts as its runtime,
    and with it the interpreter beside it; that program would run as the
    app's child, under the permissions macOS granted the app (microphone,
    folders), which a process of the session does not hold on its own. The
    argument "whoever sets the app's environment can already do worse"
    therefore does not hold for a signed app with a hardened runtime, which
    ignores `DYLD_*` precisely so its environment cannot choose its code.
    So `app_runtime_override` honours the variable only when
    `cfg!(debug_assertions)`; a release runs its bundle, or its managed
    runtime at the pin, and the interpreter is always the one that runtime's
    layout holds. The update check written for a Code mode runtime follows
    the same rule.
  - *The command line (`subrosa-code`).* Its operator names its runtime: a
    server or a Mac taking runs has no app bundle, and the runbook
    (`docs/runbooks/code-server.md`) names the bundle built by
    `bundle-hermes-runtime.sh` in `JUNE_HERMES_COMMAND`, from a systemd unit
    or a launchd plist the operator writes, for a release build. The
    variable stays, read in one place (`cli_runtime_override`). The
    interpreter is still never chosen by the variable directly: it is the
    one the named runtime's layout holds, and `JUNE_HERMES_PYTHON` is
    ignored in a release. Whoever sets the command line's environment is
    the person who starts it, and could run that program themselves with
    the same rights: no permission is gained.
  - A guard holds the split: the crate has exactly one read of
    `JUNE_HERMES_COMMAND`, the command line's, and every path of the app
    (the launch, the learned rules, the Code mode update check) goes through
    `app_runtime_override`
    (`the_runtime_override_is_read_once_and_the_app_lets_the_build_decide`).

Rejected: dropping the variable from the command line (it would leave a
server without a runtime to name), and a test compiled in release under a
dedicated profile (it would add a full release build of the crate to CI for
a property a source guard holds as surely).

### A runtime the app did not install (same day)

The same reasoning covers the last way a release could run a program its
own folders do not hold. When the bundle is missing and the managed install
failed or left no command, `resolve_hermes_command` used to fall back to a
Hermes of the person's own (`~/.hermes/hermes-agent/venv/bin/hermes`, then
`~/.local/bin/hermes`, `user_local_hermes_command`), and past that to a
`hermes` of the `PATH`. Both are anyone's in the session to write, so a
process of the session could have placed there the program the app starts
as its runtime, under the app's permissions.

**Rule: a release runs only a runtime it carries in its bundle or installed
itself.** Every way the app chooses its runtime, and so its interpreter
(`interpreter::find` reads it from that runtime's layout), now ends in one
of three: the bundle (`Resources/native/hermes`, inside the signed app), the
managed runtime in the app's data folder at the pin (`runtime.json`, written
last by the app's installer, once every stage succeeded), or a refusal. `fallback_without_an_installed_runtime` is the only way to the
person's own Hermes and to the `PATH`, and the launch passes it
`cfg!(debug_assertions)`: a release refuses there, before looking at
anything, with `hermes_runtime_missing` and the already translated sentence
of a damaged install ("Your assistant's tools cannot run because files they
need are missing. Reinstall Sub Rosa, then open it again."); the install's
own error, whose log path is English only, goes to the log. A debug build
keeps both fallbacks for a developer's checkout. The managed runtime is
launched only after its own install succeeded (`managed_install::after_install`
over `install_outcome`: the installer exited 0 and left its command), never
from what a failed one left.

- *The managed runtime's interpreter is its own (second pass, same day).*
  On Windows the installer always built the venv on a CPython it installed
  in `hermes-runtime/python`. On macOS and Linux it did not: upstream's
  `install.sh` runs `uv python find 3.11`, which took any 3.11 already there,
  uv's own in `~/.local/share/uv/python` or one on the `PATH`, and the venv
  linked to it (`venv/bin/python` and `pyvenv.cfg`'s `home` pointed into
  `~/.local`, seen in both data folders of a development Mac). So the
  "installed itself" above was false there: the managed runtime ran an
  interpreter from the very folder this rule refuses. `managed_install.sh` now
  does what the Windows one does: it drops every inherited `UV_*` and
  `PYTHON*` setting, `VIRTUAL_ENV`, `CONDA_PREFIX` and Termux's `PREFIX`, and
  sets `UV_NO_CONFIG=1` (no `uv.toml` nor `pyproject.toml` setting, the
  app passes it too), `UV_PYTHON_INSTALL_DIR=$runtime_dir/python`,
  `UV_PYTHON_PREFERENCE=only-managed` (which also keeps out a `.venv` found
  in a parent folder), `UV_PYTHON_INSTALL_BIN=0` (no link in
  `~/.local/bin`) and `UV_LINK_MODE=copy` (no package hard-linked to uv's
  cache). After the venv stage, and again just before the marker, it asks
  the venv's interpreter what it runs from and follows each path to its
  end: the interpreter, the prefix its standard library is found under, and
  every link inside that prefix (the standard library's folder, a module, a
  binary). It fails the install, marker unwritten, when any of them lies
  outside `hermes-runtime/python` taken under the runtime's folder resolved
  to its end, but never through a link at `hermes-runtime/python` itself:
  that folder being a link fails the install, and so does a standard
  library linked from elsewhere under a prefix inside. A link of the data
  folder's own path (macOS's `/var`, say) is resolved on both sides and
  changes nothing. A reinstall removes an interpreter folder that is a link,
  at the pin too, never what it points to
  (`managed_install::prepare_reinstall`). The patch list gains `own-python`
  on macOS and Linux, so a runtime installed before is reinstalled, its
  interpreter with it. An offline trial (network denied, the real script, uv
  0.12.8 and the venv stage of upstream's `install.sh` at the pin,
  `3ef6bbd`; the first trial took that of another commit, `2bd1977`, and a
  replay at the pin gave the same results) built the venv inside with a
  person's Python planted in `~/.local/share/uv/python`, on the `PATH`, in
  `UV_PYTHON` and the other settings, in `uv.toml`, `pyproject.toml`,
  `.python-version` and a `.venv` of a parent folder; failed without a
  marker when the runtime had no CPython of its own and none could be
  downloaded; and failed without a marker when the venv was built on an
  outside interpreter, when `hermes-runtime/python` was a link to uv's
  folder in `~/.local`, and when the standard library of the runtime's own
  CPython was a link to the one there. The same trial with the previous
  scripts linked the venv into `~/.local`, and certified both links. Not
  proven: a full online install (the dependency stages need the network).
  A link planted inside the tree after the install is not this check's
  concern: whatever can write the data folder could as well rewrite the
  venv (see the manifest below).
- *A marker certifies only the install that wrote it.* Before an installer
  runs, the app removes a tree not at the pin together with its interpreter,
  and always removes `runtime.json`, so a reinstall that fails halfway leaves
  nothing a previous marker vouches for, and nothing `installed_at` takes
  while it runs (`managed_install::prepare_reinstall`). One install runs at a
  time in the process (`managed_install::INSTALL_LOCK`): the chat, Code mode,
  the debug TUI and both homes share one `hermes-runtime`, and a caller that
  waited for another's install asks `installed_at` again once it holds the
  lock and runs what that install left. The lock is in-process only; a second
  app process is not expected (the app is single-instance), and the command
  line never installs.

- *Nothing legitimate needs the fallback in a release.* Every release ships
  its bundle: macOS (`tauri.macos.conf.json`) and Windows NSIS
  (`bundle-hermes-runtime-windows.ps1`, the `native/hermes` resource of
  `tauri.conf.json`); there is no Linux desktop release, and a Linux build is
  a developer's or the NUC's, in debug. The command line (`subrosa-code`),
  the bench (`scripts/code-eval`, which drives it) and the windowless team
  loop (`subrosa-code team run`) never call `resolve_hermes_command`: the
  command line reads its operator's `JUNE_HERMES_COMMAND` or the managed
  runtime of its data folder at the pin (`headless::runtime_command`), and
  the app's team turns run on `runtime_choice` (bundle or managed at the pin).
  `hermes-smoke.ts` probes those folders itself and never launches the app.
- *The managed runtime is trusted on the app's own install, not on a
  fingerprint.* The code holds the source tarball's SHA-256 and the pin in
  `runtime.json`. The SHA-256 is checked only when the tarball is
  downloaded, before extraction: a source tree already extracted (its
  `pyproject.toml` and `scripts/install.sh` present, its marker at the pin)
  is reused by a reinstall without being checked again. The code holds no
  fingerprint of the built environment (a `uv` venv, not reproducible byte
  for byte), and macOS gives the data folder no more protection than
  `~/.local`. A release with its bundle never reaches the managed runtime
  (the bundle comes first), so the residual case is a release whose bundle
  was removed. A manifest of the installed tree (source, venv and the
  interpreter in `hermes-runtime/python`), written at install and kept where
  the session cannot write, would close it; none exists today, and it is not
  invented here.
- Guards (`hermes_bridge/release_runtime_tests.rs`): a release refuses
  without asking for the person's own Hermes, whether or not the install
  failed; the refusal is the translated sentence; a debug build keeps its
  fallbacks. The decisions are pure functions tested both ways: the launch
  runs the managed command only for a succeeded install that left it; an
  install succeeds only when its installer exited 0 and left its command;
  `installed_at` refuses a managed tree with no marker, another commit or
  older patches, and takes the same tree at the pin; a reinstall starts
  without the last marker; a second install waits and finds the first one's
  runtime; a reinstall removes a linked interpreter folder and not its
  target. The installer script is read for its settings, and run
  (`the_unix_installer_writes_its_marker_only_over_its_own_python`, Unix,
  offline): the real script, as the app runs it, over a tree already
  extracted whose upstream installer is a stand-in, writes its marker over
  a venv built on the runtime's own CPython reached through a linked data
  folder, and fails without one over a venv built outside, through a
  linked `hermes-runtime/python`, or with a standard library linked from
  outside. The stand-in CPython reports what CPython reports from a venv
  (its interpreter as invoked, its prefix above `pyvenv.cfg`'s `home`), and
  the check's own probe runs on the host's Python over real links. A runtime
  found runs by the very path it was found at, whatever it comes from, and a
  release refuses one named by its name alone, which the `PATH` would
  resolve (`resolution_of`, run for each origin in both builds). A source
  guard names every expression the crate builds a command from (the path a
  runtime was found at, the managed install's command, and in the debug
  fallback only the person's own Hermes and a `hermes` of the `PATH`): a
  new one fails it until it is named. Another holds every function that
  runs a managed install script to return the outcome of that script's exit
  status. A guard also holds the launch to one call of the fallback with
  `cfg!(debug_assertions)`, and both its calls of `resolution_of` to the
  same, and keeps every other file away from the
  user-local Hermes and the `PATH` fallback (the fallback and
  `resolution_of` live in `hermes_bridge/managed_install.rs`, which names
  those two sources once each, in the fallback's debug branch). That no release profile turns
  debug assertions back on stays the interpreter's guard.

Rejected: keeping the user-local fallback in a release behind a check of its
owner or permissions (the person owns it either way, which is the problem),
and refusing the managed runtime in a release (Windows 1.0.3 shipped without
its bundle, and the managed install is the first-launch way back for such a
build; the release workflow now fails a Windows build without it).
