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
