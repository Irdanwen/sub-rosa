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
by the app's installer after it checked the source tarball's SHA-256), or a
refusal. `fallback_without_an_installed_runtime` is the only way to the
person's own Hermes and to the `PATH`, and the launch passes it
`cfg!(debug_assertions)`: a release refuses there, before looking at
anything, with `hermes_runtime_missing` and the already translated sentence
of a damaged install ("Your assistant's tools cannot run because files they
need are missing. Reinstall Sub Rosa, then open it again."); the install's
own error, whose log path is English only, goes to the log. A debug build
keeps both fallbacks for a developer's checkout. The managed runtime is
launched only after its own install succeeded (`installed.is_ok()`), never
from what a failed one left.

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
  fingerprint.* The code holds the source tarball's SHA-256, checked before
  extraction, and the pin in `runtime.json`; it holds no fingerprint of the
  built environment (a `uv` venv, not reproducible byte for byte), and macOS
  gives the data folder no more protection than `~/.local`. A release with
  its bundle never reaches the managed runtime (the bundle comes first), so
  the residual case is a release whose bundle was removed. A manifest of the
  installed tree, written at install and kept where the session cannot
  write, would close it; none exists today, and it is not invented here.
- Guards (`hermes_bridge/release_runtime_tests.rs`): a release refuses
  without asking for the person's own Hermes, whether or not the install
  failed; the refusal is the translated sentence; a debug build keeps its
  fallbacks; and a source guard holds the launch to one call of the
  fallback with `cfg!(debug_assertions)`, the managed runtime to a
  succeeded install, and every other file of the crate away from the
  user-local Hermes and the `PATH` fallback. That no release profile turns
  debug assertions back on stays the interpreter's guard.

Rejected: keeping the user-local fallback in a release behind a check of its
owner or permissions (the person owns it either way, which is the problem),
and refusing the managed runtime in a release (Windows 1.0.3 shipped without
its bundle, and the managed install is the first-launch way back for such a
build; the release workflow now fails a Windows build without it).
