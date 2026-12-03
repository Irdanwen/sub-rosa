---
status: accepted
date: 2026-10-25
---

# ADR-0140: The jail writes nothing that is read outside it

Amends [ADR-0006](0006-embed-hermes-sandboxed-runtime.md) and
[ADR-0014](0014-per-session-working-folder.md). A security fix to 1.97.0,
shipped on its own, ahead of the two plans that hold numbers 0122 to 0139.

## Context

The sandboxed runtime runs under a Seatbelt write-jail. Until this ADR the
jail could write its whole home (`$HERMES_HOME`, `app_data/hermes`) and the
runtime's installation (`hermes-runtime/`, source and virtualenv), and that
home was shared with processes that are not jailed. Three audits, run for
real under the profile with no paid call, showed what that meant:

- A jailed process writes `config.yaml` (`command_allowlist: ["*"]`,
  `approvals.mode: off`) or `.env` (`HERMES_YOLO_MODE=1`), and the next
  dangerous command runs without asking: the approval mode is read at every
  call, the allowlist at every session, `.env` at every start.
- The gateway, started by launchd outside the jail, runs `cron/jobs.json` (a
  `no_agent` job runs a `scripts/` file), loads `hooks/` and `plugins/`,
  executes `bin/tirith`, dispatches `kanban.db` tasks to full agents,
  follows `active_profile` into `profiles/<p>/` (its service definition
  names no profile), and opens `logs/gateway.log` by name at every start.
  The unrestricted runtime runs the same `bin/`, `node/`, `lsp/`,
  `mcp-installs/`.
- Even with every one of those files read-only to the jail, the shared home
  stayed a way out: the gateway delivers, at its start and with no person,
  the delegation results it finds in `state.db` (`internal=True`, route and
  text chosen by whoever wrote the row) and resumes the turns its store
  marks interrupted, as full agents outside the jail; a folder of the jail's
  own, carrying links, could be renamed into the place of `logs/`, which
  launchd then writes through; and the jail could stop the gateway at will
  for launchd to start it again.

Closing those one file at a time had already failed twice. Their common
cause is one home written by the jail and read with authority by processes
that are not jailed.

## Decision

1. **One home per runtime mode.** The sandboxed runtime lives in
   `<app data>/hermes-sandboxed/`, with its own `state.db`, sessions,
   workspace and logs (`hermes_bridge/home_split.rs`). The unrestricted
   runtime, the gateway, routines, messaging, task boards and the app's
   settings changes keep `<app data>/hermes/`, the shared home, which the
   jail cannot write at all: its profile closes it as a whole, every
   ancestor included. No process outside the jail runs, resumes or delivers
   anything from the sandboxed home: the gateway is always started on the
   shared home, whichever runtime asks for it. The app reads the sandboxed
   home as data only (the list of conversations, a transcript, the files of
   the workspace), through the sandboxed runtime when it runs, or through a
   one-off reader when it does not, and never follows a link there to write.
   That reader runs under a profile of its own, written fresh at every start
   (`hermes-sandbox-reader.sb`): the jail of that home with no working folder
   and no agent CLI state, whatever the last session had, and one more write
   grant, its answer folder `<app data>/hermes-reader-results/` (never the
   temp folder the sandboxed runtime shares). Where sandboxed
   processes run jailed and that profile is missing, the reader does not run
   (it fails closed); it never reads the jail's home from outside the jail.
   When the app opens a runtime's `state.db` in its own process (a task's
   replies, the account backfill), it opens it read only, with
   `trusted_schema=OFF`, `cell_size_check=ON`, `query_only=ON`, SQLite's
   defensive mode and no extension, and attaches none of its own databases
   to it.
2. **Each conversation has one owner home, and is read and written there
   only** (`hermes_bridge/session_owner.rs`). The owner is, in order: the
   shared home for a routine's run (`cron_*`), whatever is recorded; the home
   the app recorded when the conversation was created or resumed
   (`hermes-session-homes.json` beside both homes, written by the app
   alone, from the mode of the runtime that did it); the shared home when its
   database has the conversation (one from before the split, a gateway's);
   otherwise the sandboxed home. A shared database that exists but cannot
   be read counts as having the conversation (it fails closed). The webview
   tells the app where a conversation was created or resumed, and the app
   refuses to move to the sandboxed home one the shared database has, unless
   it was copied at the split (`hermes-split-sessions.json`): a resume that
   worked on the sandboxed runtime proves nothing for an identifier the jail
   could have written. The app never asks the sandboxed home first
   and the shared one on a 404: the jail could otherwise answer for a
   conversation of the unrestricted side by writing one under its
   identifier. A conversation present in both homes (copied at the split)
   is listed, read, matched to a task and mirrored to the account from its
   owner only; the other copy is not read. The account backfill keys its
   progress by home.
3. **Inside its own home, the jail writes only its working state.** The
   profile closes the home and the installation as a whole, after every
   other grant (its temp folder, the working folder, the agent CLI opt-in), and
   re-opens only `workspace/`, `sessions/`, `logs/`, `cache/`, `images/`,
   `image_cache/`, `audio_cache/`, `state.db` and its SQLite side files,
   `verification_evidence.db` and its side files, and `auth.lock`. What the
   jailed runtime itself reads with authority for its next sessions stays
   closed and is written by the app at every start: `config.yaml`, `.env`,
   `SOUL.md`, `plugins/`, `skills/`, `profiles/`, `active_profile`, `cron/`,
   `hooks/`, `memories/`, so a jailed session cannot turn off the approvals
   of the next one. The list was measured: the pinned runtime ran its
   dashboard, a session, and a turn played by a local fake model calling
   terminal, background process, file read, write, patch and search, todo,
   skills, session search, delegation and an image attachment;
   `scripts/jail-eval/runtime_lives.py` repeats that run as a test. What the
   rules guarantee, exactly: in the re-opened state other than the
   workspace (and in the workspace's `uploads`), the kernel refuses to
   create a symbolic link, a pipe or a socket (`file-write-create` of those
   node types) and to make a hard link (`file-link`); the workspace itself
   is the session's folder and may hold all of them, since nothing outside
   the jail opens its files by name with authority (the app writes uploads
   as new files only). The name of each re-opened folder cannot be created
   as a symbolic link, nor removed or renamed (`file-write-unlink` on that
   name), so no folder of the jail's choosing takes its place. Links,
   second names, pipes, sockets and devices left from before are removed
   at every start of the sandboxed home.
4. **The runtime's installation is not a write root** (as in the CLI's own
   profile).
5. **No signal leaves the jail.** The profile refuses signals to other
   processes (`(deny signal (target others))`) and allows those within the
   same sandbox, so the runtime still stops its own children, in their own
   process groups too, while the app, the gateway and the unrestricted
   runtime are out of its reach. For the kernel, "others" means another
   process group: so the runtime (and the one-off reader) starts in a
   session of its own (`setsid`, `sandbox_profile::own_session`), not only
   a group of its own, because `setpgid` cannot cross sessions and nothing
   it starts can then join the app's group, from where a signal to the app
   would no longer count as going to "others". Stopping a jailed runtime
   kills its group and, gathered before, every process descending from it,
   still in its session, or carrying the mark (`SUBROSA_JAIL_MARK`) each
   jailed spawn passes down (`jail_reaper.rs`), and every orphan whose
   profile is the jail's, whoever is responsible for it (a spawn with the
   private disclaim attribute changes nothing): the kernel is asked whether
   that process may look up a marker service only this installation's jail
   profiles allow (`xyz.carpediem.subrosa.jail.<hash of the app's own
   executable path>`, held by nothing, so a development build beside the
   installed app neither sweeps nor is swept by the other) and is refused a canary
   no profile of the jail allows (`xyz.carpediem.subrosa.jail-canary`), so
   a tool's profile that allows everything is left alone, the system's
   services the app uses (WebKit's, under their own profiles) are spared
   whatever their name or path, and a copy of a program under a `.xpc` name
   is not (a path asked of another process is always answered "denied",
   measured; a service name is answered truly). An orphan of the jail is
   also a jailed process whose jailed parent is one, or whose parent has
   just ended: a loop that forks and exits leaves its newest pid with a
   parent still exiting; what a live runtime started has the runtime, then
   the app, above it and is spared. The sweep freezes (`SIGSTOP`) what it
   finds, with its whole process group when that group lives in a session
   other than the app's (every jailed spawn starts one, and no process can
   join a group of another session), and looks again, until several passes
   in a row find nothing new or five seconds have passed; then it kills
   (`SIGKILL`) everything frozen and the frozen groups. A sweep that ended
   quietly left everything it found stopped (a member of a frozen group or
   a child of a frozen process still running is found again, and a pass
   that finds one is not quiet), and a stopped process starts nothing; a
   frozen parent, unlike a killed one, keeps its children its own until
   the next pass finds them. A process that forks and exits in a
   tight loop lives a few microseconds under each pid, less than it takes
   to ask about it: a process is known by its pid and its start time, never
   its pid alone (such a loop reuses pids within seconds), and both are
   checked again just before each signal (see the second addendum of
   2026-11-03), an answer about a
   process that ended while being asked is not kept, and a pass that met
   one proves nothing. Measured: without these, a loop forking as fast as
   it can survived 18 sweeps out of 20 (each answer was about a pid already
   gone, and only a jailed orphan's group was frozen); with them, none of
   20 runs of the reaper's tests left anything. The sweep also runs at the app's start for
   each runtime an earlier run left a record of (what its jail left
   behind), and after a one-off reader (a reader runs when no sandboxed
   runtime is up); never over the whole machine without a floor (see the
   addendum of 2026-11-03). A sign-in's leftovers
   die by their mark only, its runtime being up. What stays open: a
   process that calls `setsid()` again at every fork, faster than a pass,
   could outrun the freeze until the deadline; it keeps the jail and none
   of the app's privacy grants.
6. **The jail reaches only the system services it was measured to need.**
   A jailed process inherits the profile, but a service it asks to act runs
   outside it: LaunchServices started an application (`open -n X.app`),
   Shortcuts ran a shell script, and the privacy grants the app holds
   (Accessibility, posting events, recording the screen) answered yes under
   the jail, so a jailed process could type into another application or
   drive the dictation helper. The profile is `(deny mach-lookup)` with an
   allowlist (`ALLOWED_MACH_SERVICES`):
   - `com.apple.system.opendirectoryd.libinfo`: users, groups and name
     resolution; without it nothing starts.
   - `com.apple.cfprefsd.agent` and `com.apple.cfprefsd.daemon`: reading
     preferences.
   - `com.apple.FSEvents`: watching files (Node, language servers).
   - `com.apple.trustd.agent`: certificate trust for Go, Swift and
     Security-framework TLS.

   It was measured by removing each candidate in turn (the auditor's
   nineteen and more) under Python (users, name resolution, subprocesses,
   TLS to a real host), Node (child processes, TLS, `fs.watch`), git and
   curl over HTTPS, a Go binary's TLS and `defaults read`, then confirmed by
   the pinned runtime's own session with every tool, TLS to a real host,
   file watching, a refused `open` and a refused Accessibility check
   (`runtime_lives.py`). Everything else is refused: LaunchServices and
   Apple events, Shortcuts, login items, the Dock, the Services menu, the
   window server (no screenshot, no synthesized key or click: the display
   answers 0), the privacy daemon (every privacy preflight answers no), the
   pasteboard and the keychain daemon. And `(deny user-preference-write)`:
   preferences are written by `cfprefsd`, outside the jail, and read by
   every program that starts later. What needs no rule, measured and kept
   by a test: launchd refuses `launchctl bootstrap`, `load`, `submit` and
   `setenv` to any sandboxed process; setuid programs (`crontab`, `at`)
   cannot be executed under a profile. What stays reachable, by design: the
   network over IP to other machines, and so any service listening there;
   reading the person's files but for credential stores.

   The temp folders (H1). The jail writes one temp folder, its own
   (`$TMPDIR/sr-jail`, made by the app, never through a link, and given as its `TMPDIR`,
   short so a socket path in it stays under 104 bytes), and not
   `/private/tmp`, `/private/var/tmp` or the app's `TMPDIR`: other programs
   keep their sockets there (a database's `.s.PGSQL.5432`, a terminal
   multiplexer's, a browser bridge's), and a jail allowed to write such a
   folder could rename one of them, or the folder holding it, into its own
   and connect there (measured by the audit). Nor can it plant a fake
   server where a multiplexer looks for its own. The folder's own name (and
   the reader's answer folder's) is closed to the jail (`(literal ...)` after
   the grant): it writes inside, never removes, renames or chmods the
   folder, nor puts a link in its place; and the app makes it without
   following a link (made with its mode, opened `O_NOFOLLOW|O_DIRECTORY`,
   its mode set on that descriptor, checked as a folder of this account).
   What breaks: a tool that writes `/tmp` or `/var/tmp` by name rather than
   through `TMPDIR`.

   UDP is refused outright (final pass): a broadcast or a multicast datagram
   reached a listener of this machine on `0.0.0.0` (measured). Name
   resolution goes through `mDNSResponder`'s socket, not UDP, and HTTP/3
   clients fall back to TCP; a tool that sends its own DNS queries (`dig`)
   fails.

   The loopback (H2). TCP to the machine itself (`localhost`,
   which the kernel matches for 127.0.0.1, `::1` and the machine's own
   addresses) are refused but for the ports the app names at each start:
   its proxy (models and the built-in MCP servers), the runtime's own
   dashboard, and the local MCP servers the person set (from the app's
   record). Every port is known before the runtime starts; when one
   changes (the proxy restarted), the runtime is started again with a new
   profile. IPv6 is refused outside them (`tcp6`, `udp6`): an IPv4-mapped
   address (`::ffff:127.0.0.1`) would reach any local port, and the
   `ip6` filter, measured, makes the loopback rule lapse; clients fall back
   to IPv4 for the internet. What breaks: a local server a sandboxed
   session starts itself and then calls, a local database, an IPv6-only
   network. What remains: a service of this machine listening on another
   machine's reach (all interfaces) is reachable from the network as from
   any other machine on it. And a limit of the rule language: a network
   filter names only `*` or `localhost` (measured: "host must be * or
   localhost"), so the machine's other addresses are refused only as far as
   the kernel counts them as `localhost`. Measured: 127.0.0.1, `0.0.0.0` and
   the Wi-Fi address (en0) are; a VPN or Tailscale interface's address and
   a `lo0` alias (127.0.0.2, which needs root to exist) could not be
   measured here, none being up. A sign-in address, on the other hand, is
   accepted only on a public, global unicast address.

   Unix sockets are a door of their own (M1): the ssh agent behind
   launchd's per-user listener answered the jail, so did gpg's, and a
   container engine's, a terminal multiplexer's or an editor server's
   would run a command outside it. The profile refuses every unix-socket
   connection but to the jail's own temp folder, its home, its working
   folder, name resolution (`/private/var/run/mDNSResponder`, without which
   `getaddrinfo` fails) and the system log; and, whatever a grant spans,
   never to a credential store, launchd's listeners
   (`com.apple.launchd.*/` under `/private/var/run` and `/private/tmp`),
   `/private/var/run/docker.sock` or a container engine's folder (Colima,
   OrbStack, Rancher, Lima), every app's container and group container
   (`~/Library/Containers`, `~/Library/Group Containers`, Docker Desktop's
   among them) and Podman's (`~/.local/share/containers`). Since the jail writes no
   shared temp folder (H1), no other program's socket can be brought into
   those places, and a working folder may be no temp or run folder of the
   system (`/private/tmp`, `/private/var/tmp`, `/private/var/folders`, the
   app's `TMPDIR`, `/private/var/run`, nor anything under one), nor a folder
   of the person's that programs outside the jail run or read at login:
   `~/Library/LaunchAgents` (agents launchd starts), `~/Library/Application
   Support` (every app's data and scripts, Sub Rosa's own among them),
   `~/Library/Preferences`, `~/Library/Scripts`, `~/Library/Services`,
   `~/Library/Containers` and `~/Library/Group Containers`. A jailed process inherits neither `SSH_AUTH_SOCK`,
   `GPG_AGENT_INFO`, `DOCKER_HOST` nor a multiplexer's variables. Measured
   without breakage: Python (multiprocessing's own sockets included), Node,
   git and curl over HTTPS, and the runtime's session.

   launchd answers `launchctl kickstart`, `kill`, `bootout` and `disable`
   from a sandboxed process (measured on a test agent the measurement
   created and removed): they go over the bootstrap port every process
   holds, which no profile rule filters (`mach-bootstrap`, `job-creation`,
   `system-privilege`, `mach-priv*` and others measured, none refuses them;
   `process-info*` only crashes the client). The profile refuses running
   `/bin/launchctl`, and a copy of it is killed by the system for leaving
   its signed place. What remains: a program that speaks launchd's private
   protocol itself could stop, restart or disable one of the person's
   agents or the app (availability, not a program run outside the jail:
   launchd starts only what an agent already declares).

   Starting the jail with the app's privacy responsibility disclaimed
   (`responsibility_spawnattrs_setdisclaim`) was measured too: it also makes
   every preflight answer no, but the runtime then loses the folders macOS
   protects for the app (Documents, Desktop, Downloads: "Operation not
   permitted"), where a person's working folder usually is. The allowlist
   gives the same answers without that loss, so the spawn keeps the app's
   responsibility; see Alternatives.
7. **Every command the app runs names `--profile default`**: the dashboard,
   `gateway start`, `mcp login`, `skills reset`, `skills tap` and the
   developer terminal, whatever profile the webview asked for. The runtime
   follows `active_profile` only when no profile is named, and the launchd
   service it writes names none, so the app also removes `active_profile`
   before every start and before the gateway starts.
8. **The app writes `.env` at every start** from its own record
   (`hermes-settings.json`, in its data folder), which keeps only the keys
   the pinned runtime declares Settings write (`_env_schema` in
   `subrosa_admin.py`, refreshed before every start and with every change).
   An allowlist: a package index (`PIP_INDEX_URL`), a base address or any
   unknown key is refused, and `PUT /api/env` with such a key answers 422
   with the reason before anything is written. Never, whatever the source:
   `HERMES_*`, `SUDO_*`, `TERMINAL_*`, `TIRITH_*`, the gateway's network
   doors (`API_SERVER_*`, which would open a full agent on a local port,
   `WEBHOOK_*`, `GATEWAY_*`) and `*_PROXY`; no setting switches on the
   `api_server`, `webhook`, `msgraph_webhook` or `relay` platform. The
   import of the existing file and a skill's setup keep credentials only;
   a messaging platform's address, port, home channel or allowlist comes
   only from that platform's own setting.
9. **Settings changes are made by the app, outside the jail, on the shared
   home.** The admin routes the Settings screens call (MCP servers, the
   catalog install, skills, toolsets, `PUT /api/config`, `PUT`/`DELETE
   /api/env`, messaging platforms, routines) run once in a short-lived
   process of the app (`hermes/subrosa_admin.py`), one change at a time.
   After a change that worked, the app copies the keys a person owns into
   its record and writes them back at every start of either home
   (`admin_settings::apply_overlay`); the sandboxed home's `config.yaml` and
   `.env` are also written again right away from the base rendered at its
   last start (`admin_settings::reapply`). The approvals, the allowlist,
   hooks, plugins, the model and the routines' gate stay the app's.
   Skills a person installs land in the shared home and the sandboxed
   runtime reads them there; the bundled skills are copied into each home
   by the app before it starts.
10. **What a jailed process could plant in the shared home before this fix
   is set aside once.** First the links: every symbolic link of the shared
   home (a folder that is one included, `scripts/` or `skills/` say) is set
   aside without anything read through it, and every file with a second
   name (a hard link to `/private/tmp/...`) is replaced by a copy of itself,
   so its contents stay (the session database may be one) and the other
   name no longer reaches it; the person's workspace keeps its own links.
   And the app never writes a file it owns in place: it writes a new file
   beside it and renames it over (`home_prep::write_owned`), refuses a
   folder on the way that is a link. Then the app moves
   into `<app data>/quarantine/<date>/` (never deletes), writing the
   manifest one line per item as it goes: everything in `bin/`, `hooks/`,
   `scripts/`, `mcp-installs/`, `plugins/` (but the guard) and `profiles/`,
   the task board (`kanban.db`), who may write to the messaging gateway
   (`pairing/`, `platforms/pairing/`), `lsp/`, `node/`, `processes.json`,
   and the routines that run a script or no agent. Skills and memories a run
   may have written are flagged in `flagged.json` and left in place (a skill
   is the runtime's own only when its exact name is in the bundled
   manifest). The gateway is restarted once so nothing it loaded stays. A
   notice, once, as a banner where the app opens and in Settings › Agent,
   lists what was moved (without claiming none of it was the person's) and
   what was flagged, says what to do again, and lets the person put back
   the items they choose, one by one, after a confirmation that lists what
   will run outside the sandbox again: the app moves them from
   `quarantine/<date>/` into the shared home, outside the jail, and the
   gateway is restarted to take them. A link, a pipe, a socket or a device,
   or a folder holding one, is never put back. The app writes a file it
   owns only when no folder on the way from the home is a link.
11. **Each side signs in to an MCP server on its own.** `mcp login` runs in
   the home of the session that asks, under the reader's jail for a
   sandboxed one; its tokens stay in that home (`mcp-tokens/`, runtime
   state). No refresh token is copied from the shared home into the jail's,
   so nothing the unrestricted side was granted becomes the jail's. The
   authorization address the sign-in prints opens by itself only when it is
   a plain address (ASCII, no control character, backslash or user
   information) whose origin is the MCP server's own or an authorization
   server it declares (RFC 9728 metadata, then that server's own, at most
   four, none with a query, fragment or dot segment), the server taken from
   the app's record of the person's settings; what opens is the address as
   the app re-serialized it. A local or private origin counts only when it
   is the configured server's own host and port: every other address is
   judged by its text (`localhost`, with or without a final dot, `.local`)
   and by every address its name resolves to, which must all be public
   global unicast (IPv4 outside the reserved ranges, IPv6 within 2000::/3
   outside Teredo, documentation and 6to4; an IPv4-mapped one judged by the
   IPv4 inside; IPv4-compatible, NAT64, site-local, unique local and
   link-local refused),
   and each metadata request goes to the addresses so checked, never
   resolved again. Any other address is shown to the person with its host,
   and they decide.
12. **The copy of the conversations at the split never stops a start.** A
   copy that fails is logged, said in the notice, and tried again at the
   next start while the sandboxed home has no database of its own; until
   then those conversations open from the shared home.
13. **Nothing resumes on its own.** In the shared home too, the gateway's
   window for re-running interrupted turns at its start is one second (0
   means "always" to the runtime) and its delivery ledger is off.
14. **Every `git` the app runs on a folder the jail writes is jailed and
   neutralized** (`hermes_bridge/jailed_git.rs`). The code review and the
   council read a session's working folder with git, outside the jail,
   and git obeys the folder: measured, a `[core] fsmonitor = <cmd>` the jail
   wrote into `.git/config` ran when the app ran `git status` (in 1.97.0
   and on main). Now each command carries its own configuration, which
   outranks the folder's (no system or global file, `core.fsmonitor=false`,
   hooks at `/dev/null`, no external diff, no ssh command, no protocol, no
   attributes file, in-tree attributes read from the empty tree with git
   2.42 and later, optional locks off, `LC_ALL=C`); diffs ask for no
   external diff and no textconv; a past file is read with `cat-file blob`,
   never through a filter. Before each command the configuration git
   would read is listed (includes followed), and a filter, a diff command,
   a textconv or a merge driver defined there refuses the folder: no
   setting turns those off, and `.git/info/attributes`, which the jail
   writes too, could name them. And on macOS git runs under a profile that
   refuses by default (on Apple's `system.sb`): it runs only git and its
   helpers, reads git's installation, the system's libraries, the
   repository (its working tree, and a linked worktree's store when the
   `.git` file names one under `<store>/worktrees/`, never anywhere else)
   and a temp folder of its own, writes only that folder, and reaches no
   network; a filter planted between the check and the command does not
   even start `/bin/sh` there. The profile is passed as an argument
   (`sandbox-exec -p`), never through a shared file another call could be
   rewriting. Each layer stops alone what it covers, measured with a
   planted script that leaves a mark, prints a secret file from outside
   the folder and calls a local listener (plain git does all three): the
   command's configuration and options stop what they outrank and keep git
   out of submodules and on its own working tree; the check stops a
   program defined in the configuration git reads for the folder, not one
   planted after it; the profile stops what runs, whenever it was planted.
   And every git the app runs has a time limit (see the second addendum of
   2026-11-03). The
   process keeps the app's privacy responsibility: measured, a git started
   with it disclaimed cannot read a folder under `~/Documents` ("Unable to
   read current working directory: Operation not permitted"), where
   working folders usually are; the profile bounds what those grants reach.
   What remains: what git prints of the repository goes to the review and
   the council, as before.

## What the person sees

- One list of conversations: both homes are merged, each conversation shown
  from its owner, a copy in the other home not shown. At the first start of the sandboxed home, the
  conversations of the shared home are copied into it once
  (`VACUUM INTO`), so a conversation from before continues in either mode:
  sandboxed in the copy, unrestricted in the original. The copy stops there:
  a conversation continued on one side after the split does not change on
  the other.
- Routines, messaging channels and task boards run on the unrestricted side,
  in the shared home, as before; the "In a sandboxed session" line in
  Settings › Agent says so. A sandboxed session's files are in its own
  workspace (the Files panel lists both workspaces); files you attach go to
  the shared home's `workspace/uploads`, which the sandboxed runtime reads
  and cannot change.
- In a sandboxed session the runtime's own memory tool, its skill writer,
  its scheduling tool, its kanban and project tools, the scanner's and the
  language servers' self-install fail with "operation not permitted"; the
  soul and Settings › Agent say where the person changes them. Sub Rosa's
  own memory is unaffected.
- A settings change takes about half a second more (a process starts) and
  now survives a restart.
- After the update, a notice says once what was set aside and what was
  flagged, offers to put it back, and says what to do again: pair messaging
  channels again (their pairing was set aside), install again the catalog
  MCP servers, restore the task boards if used, sign in again to MCP
  servers from a sandboxed session, find the former workspace as the
  "Unrestricted workspace" of the Files panel. The scanner and Node are
  downloaded again when needed.
- In a sandboxed session, opening a link, a file or an application from a
  tool (`open`, the runtime's own browser opening, `osascript`, Shortcuts),
  the clipboard (`pbcopy`, `pbpaste`), notifications, screenshots and
  simulated keys or clicks fail, as do the person's ssh and gpg agents,
  container engines, terminal multiplexers and editor servers; the soul and
  the session's environment note tell the assistant so, and to give the
  link or the path instead, and the "In a sandboxed session" line of
  Settings › Agent tells the person. The
  app still opens the links it shows. Writing a preference fails. Writing
  `/tmp` or `/var/tmp` by name fails (temp files go to the session's own
  `TMPDIR`), and so does reaching a local port the app did not open: a
  local database, a server the session started itself. The internet, TLS
  and file watching work as before.
- An MCP sign-in address that is not on the server's own origin, or one it
  declares, is not opened: the server row shows it with its host.

## Consequences

- **Still open:** Windows has no jail; the unrestricted mode is not jailed
  by design (its sessions read what the person and the unrestricted runtime
  put in the shared home, nothing the jail writes). A working folder is
  the person's project, written by the jail: what the person's own tools
  later run from it outside the jail (`.git/config`, hooks and
  `.gitattributes` for their own git, `.envrc` for direnv, a build script,
  an editor's workspace settings) is outside this ADR; only the app's own
  git is guarded. The machine's addresses other than 127.0.0.1, `0.0.0.0`
  and the Wi-Fi one (a VPN or Tailscale interface, a `lo0` alias) were not
  measured against the `localhost` rule. `confstr(DARWIN_USER_TEMP_DIR)`
  fails in the jail (its service is not on the allowlist); the jail's own
  `TMPDIR` is enough for the command-line tools' shims, which then print no
  warning (measured with `git` and `python3`).
- **Tests:** the profile's write grants are pinned by hand and the shared
  home is never one (`the_write_grants_are_exactly_the_declared_list`); the
  kernel refuses every vector, every write in the shared home, a carrier
  folder in a re-opened folder's place and any signal to a process outside
  the jail, any join of the app's process group, every service that starts
  a program, the window server, the privacy daemon and the pasteboard (with
  a control that each allowed service answers), every privacy preflight,
  `open` of an application, `launchctl` and `defaults write`, a write by
  the runtime in the reader's answer folder; a sandboxed session is told to
  give links (`sandbox_profile_tests.rs`); a process that left the
  runtime's session dies with it (`jail_reaper.rs`); an owned file is
  replaced, never written through a link (`home_prep.rs`); a sign-in
  address opens only on a declared origin (`mcp_oauth_origin.rs`); the gateway starts on the shared
  home even when the sandboxed runtime asks, the routines and a
  conversation the jail does not own are never asked of the sandboxed
  runtime, the list keeps each conversation from its owner, the reader fails
  closed without its profile, the conversations from before are copied
  once and a failed copy is said and tried again (`home_split.rs`); the
  owner rules, the hardened read options with defensive mode, a sandboxed
  resume that cannot take a shared conversation, an unreadable shared
  database that fails closed (`session_owner.rs`); the
  backfill mirrors from the owner only (`account/conversations.rs`); each
  side signs in on its own home (`hermes_bridge.rs`); only
  declared keys reach `.env` and an import keeps no `API_SERVER_KEY`
  (`admin_settings.rs`, `admin_once.rs`, `home_prep.rs`); the shared home's
  plants are set aside once, its links set aside or cut, the notice says
  what to do again, the person puts back only what they choose and never a
  link, a skill is matched by its exact name
  (`quarantine.rs`); under the real runtime, in
  its own home, no vector (in either home) can be planted and the next
  session still asks, a left-over profile is neither followed nor kept, the
  runtime lives with its home read-only and the service allowlist (TLS to a
  real host, file watching, `open` refused, Accessibility answering no),
  the jailed reader reads the sandboxed home, and every settings change
  succeeds from the app while the same change from the jail is refused
  (`jail_runtime_tests.rs`, ignored, free; `runtime_lives.py` now also
  reaches a real host, refuses a local port it was not given and a write in
  `/private/tmp`). The sixth pass adds: no outside socket can be renamed or
  linked into the jail, nor a fake multiplexer planted; only the loopback
  ports given answer, not one through an IPv4-mapped address; no grant is
  ever written empty (`sandbox_profile_tests.rs`); a copy under a `.xpc`
  name dies with the runtime and an orphan of another profile is spared
  (`jail_reaper.rs`); a temp or run folder is no working folder
  (`hermes_working_dir.rs`); a name is judged by every address it resolves
  to (`mcp_oauth_origin.rs`); the developer terminal gets the jail's
  environment (`hermes_bridge.rs`). The seventh: the jail cannot remove,
  rename, chmod or replace its temp folder, and the app never makes one
  through a link; no app container's socket answers; a disclaimed orphan
  dies and an allow-everything profile is spared (`jail_reaper.rs`); only
  a public global unicast address passes (`mcp_oauth_origin.rs`). The pass
  before adds: no agent's,
  engine's or multiplexer's unix socket answers the jail while its own do,
  no agent variable is inherited, `launchctl` does not run, a Python that
  resolves users and names still lives (`sandbox_profile_tests.rs`); an
  orphan Apple program without the mark dies with the runtime
  (`jail_reaper.rs`); a pipe or a socket is never put back
  (`quarantine.rs`); a link higher on the way to an owned file is refused,
  the guard plugin is never written through a linked `plugins`
  (`home_prep.rs`, `guard.rs`); a session identifier is taken exactly or
  refused (`session_owner.rs`); only a plain address opens, as
  re-serialized, and no private issuer is asked (`mcp_oauth_origin.rs`).
  The final pass: neither the code review nor the council runs an
  fsmonitor, a filter, an external diff or a textconv planted in the
  working folder, each of the two layers alone holding
  (`jailed_git.rs`, `council/evidence.rs`, `code_review/tree.rs`); a
  process that forks and exits as fast as it can dies with the runtime,
  found by its mark or only as an orphan of the jail, and what a live
  runtime started survives the start sweep; a pass that met a process gone
  while asked is not quiet, and an answer about an ended process is never
  reused for its pid; the child of an orphan of the jail is one; a
  reader's leftover that dropped the mark dies with its frozen parent
  (`jail_reaper.rs`); each installation has its own marker, no datagram
  leaves the jail (`sandbox_profile_tests.rs`); no login folder is a
  working folder (`hermes_working_dir.rs`).
  Each test was checked by breaking the rule it holds.

## Alternatives rejected

- **Closing the shared home file by file** (this ADR's first two passes): a
  denylist, then an allowlist inside a shared home; each audit found one
  more file a process outside the jail obeyed, then a database row it acted
  on. The cause was the sharing.
- **Patching the runtime** to read its settings from elsewhere, to pin its
  profile or to stop delivering delegations: the fork carries no new managed
  patch.
- **A second, unjailed dashboard kept running for settings**: a process
  lifecycle (ports, tokens, reaping) for a change a person makes a few times
  a month; a one-shot process costs half a second.
- **A denylist of system services** (the previous pass): it closed
  LaunchServices, Shortcuts and the rest by name, and left the window server
  and the privacy daemon open, through which the app's Accessibility and
  event grants reached the jail. A service macOS adds is refused by the
  allowlist until it is measured; a tool that needs one fails visibly.
- **Disclaiming the app's privacy responsibility at the spawn**: measured,
  it gives the same no to every preflight, and takes away the protected
  folders (Documents, Desktop, Downloads) a sandboxed session works in.
- **Reading a conversation from the sandboxed home first and the shared one
  on a 404**: simple, and it let the jail answer for any conversation of the
  unrestricted side by writing one under its identifier.
- **Copying the unrestricted side's MCP sign-ins into the jail's home**: it
  spared a second sign-in, and handed the jail refresh tokens it was never
  granted.

## Addendum 2026-11-03: a test barrier, a production belt, and the crashes they answer

**The incident.** The Mac froze and had to be restarted three times while
the reaper's mutation campaign ran on the live worktree. At least twice the
mutant in place was `if !under && false {` in `orphan_of_the_jail`: it
drops "does this process run under the jail?", so every process whose
chain of parents reaches launchd answers as an orphan of the jail. Tests
call `reap_jailed_orphans()` and `sweep(..., orphans = true)` for real, over
the whole machine: under that mutant the sweep froze (`SIGSTOP`) and then
killed the person's applications whose parent is launchd (the Dock, the
Finder, the terminal). A Mac whose Dock and applications are frozen is a
frozen Mac. Each crash also left the mutant in the worktree until the
coordinator restored it from the run's journal. Nothing in the code under
test could stop that, because the code under test was what had been
mutated; and even without a mutant, a test that sweeps the whole machine
while the person works, next to an installed Sub Rosa whose own runtime is
jailed, was dangerous by construction.

**The test barrier** (`jail_reaper_gate.rs`). Every signal the reaper sends
(`kill`, `killpg`) goes through one module. In tests it consults the pids
and sessions the test itself registered when it spawned them (the test
harness's `LoopGuard`, never the code under test), refuses anything else
without sending it, and fails the test naming the process it would have
hit ("the reaper would have frozen pid N, comm X"); a group is let through
only when the test created it. A thread can ask to note refusals instead
of failing (the test below), and `SUBROSA_GATE_NOTE_ONLY=1` makes a whole
run a census. The module is never mutated: the mutation runs work on a
copy made with `git archive` and check the module with `cmp` before and
after each mutant. Measured: the reaper's 17 tests sent no signal outside
what they created, except in the one test that makes every process answer
as the jail's, where the barrier blocked the two processes newer than the
spawn that the test had not created (a compiler and a `sleep`), and the
belt spared the 351 older ones.

**The production belt** (`Belt` in `jail_reaper.rs`), independent of the
"is it the jail's?" answer: the reaper never signals pid 1 or below, the
app or one of its ancestors, a process of another user, or a process that
started before the spawn the sweep is for. That floor is the mark's birth:
`new_mark()` writes the time it was made into the mark
(`jail-<seconds>-<microseconds>-<token>`), less a second for a clock that
stepped, so a record an earlier run left carries its floor with its mark.
A mark without a birth (made before this format) gives no floor, and a
sweep without a floor signals nothing. A group is frozen whole only when
its leader, if it still runs, passes the belt too. Each refusal is logged
once. The start sweep no longer runs over the whole machine: it runs for
each runtime an earlier run left a record of, with that record's mark.

**What the belt does not do.** A process started after the spawn, of this
user, that wrongly answers as the jail's is still in reach of a broken
check; the belt bounds the damage to what started since, it does not
replace the check. The tests cover each guard alone
(`the_belt_refuses_each_process_it_guards`, `a_mark_carries_its_floor`,
`a_marked_process_older_than_its_mark_is_spared`) and the dangerous mutant
as a test (`a_sweep_that_takes_every_process_for_the_jails_touches_nothing_older`:
every process answers as the jail's, and the sweep aims at nothing older
than the spawn, spares the test's older orphan and still kills its newer
one).

**The app's git, the same day.** A security review found the profile of
decision 14 too wide: it allowed by default and refused only writes, the
network and credential stores, so a filter defined in a configuration the
jail wrote and named by `.git/info/attributes` would run with almost every
read. Decision 14 now describes the profile that refuses by default, the
check of the configuration before each command, and the profile passed as
an argument instead of a file rewritten at each call (a concurrent
`sandbox-exec` could have read it half written). The mutation runs found
two holes in the tests themselves, both fixed: the test of the profile alone
proved nothing (git, run without the command's configuration, stopped at once
on the person's `~/.gitconfig`, which the profile refuses; git now never
reads a system or global file, and each layer's test checks that git did
answer), and no test planted a program inside the repository, the only place
where the profile's exec rule, rather than its read rule, is what stops it
(measured: a script there runs through `/bin/sh`, and a compiled program
runs, when exec is open).

**The fifteen-hour survival** (same pass). A test process that forked in a
tight loop outlived its test for fifteen hours and held the harness's pipes
open. The cause, measured: the sweep then knew processes by pid alone and
froze a whole group only for an orphan whose profile it had confirmed; each
member of the loop lives a few microseconds, so each question was answered
about a pid already gone, four quiet passes came in about 180 ms, and the
sweep ended with the loop still running (18 failures and 2 hangs in 20
runs). The test then failed without killing the loop, which had inherited
the harness's stdout and stderr, so the harness waited for an end of file
that never came. Both are fixed: a process is known by pid and start time,
a pass that met a process gone while asked is not quiet, the group of any
process found in a session of the jail's is frozen, and every test process
has null stdio and a guard that kills its sessions whatever the outcome
(20 of 20 runs clean since).

## Addendum 2026-11-03: the app's reads of what the jail writes (independent audit)

An independent audit of this lot (6.5/10) found that the app still read,
outside the jail and with authority, what the jail writes. Decision 14
covered what git *runs*; nothing covered what the app *reads*.

**Reads through links (present in 1.97.0).** The council read the working
folder with calls that follow links: a `leak.md -> ~/.ssh/id_ed25519` the
jail planted was read outside the jail and sent to the seats (external
models), and a retake could copy it into the session's prompt. The code
review read through a folder on the way replaced by a link. Now every file
of a folder the jail writes that the app reads goes through one function,
`confined_read.rs`: opened one component at a time from a folder held open,
never following a link (`openat` with `O_NOFOLLOW`), a regular file only
(a pipe answers at once instead of never), at most a bound. It serves the
council (git and dates modes; the dates walk also skips links), the review
(`read_current`), and the Files panel's previews, the image sent to the
model, downloads and saves, which resolved and checked a path, then read
it: they now read it again from `/` without following a link, so one put
in between is refused. Measured: under a profile like the jail's (reads
and writes refused on a credential store), `ln` to a file there is refused,
so a hard link cannot stand in for a link. The two other readers found
read names only (the mentions list skips links). `code/confined.rs` on the
code plan's branch does the same; FORK_NOTES says to make them one.

**The mark is not a proof (new in this lot).** The reaper took for the
jail's any process whose arguments or environment held
`SUBROSA_JAIL_MARK=<mark>` anywhere: a person's process started in a folder
the jail named after its mark (`PWD`) would have been frozen and killed,
and the belt let it through. Now the mark counts only as one whole
environment entry, and only on a process under the jail's profile
(`runs_under_the_jail`): every mark is given to a jailed spawn and the
profile is inherited for good, so a carrier outside the jail got the mark
some other way. Tested through the barrier: processes outside the jail
with the mark in `PWD`, as an argument, or as the exact entry are never
aimed at; a jailed carrier is.

**Git could wait for ever.** A named pipe included by `.git/config` made
every git the app runs wait without end, and the check ran synchronously on
the async runtime's thread. Now each git has a time limit (30 s; the test
uses 2 s); past it git's process group is killed (through the test barrier
in tests, which also lets through a process descending from the test
process itself, never one of the person's applications); and async callers
run the check and git on a blocking thread.

**Each layer, exactly.** The check does not read a submodule's
configuration, and `status` and `diff` went into submodules: a filter
there ran with the first two layers, only the profile stopped it. Now
`status` and `diff` always get `--ignore-submodules=all` on the command
line (measured: the same setting in the command's configuration loses to a
`submodule.<name>.ignore = none` the folder sets). Decision 14 now says
what each layer covers.

**A working tree elsewhere.** A `core.worktree` the folder sets had the
app's git describe files outside the repository (whether they exist, their
size). Measured: neither `-c core.worktree` nor the command's
configuration outranks it, `GIT_WORK_TREE` does; the app sets it to the
tree it found, the check refuses a folder that names another, and the
profile refuses even looking up the credential stores.

**A refusal is said.** The review's start returned a refused folder as
"no repository" and copied the folder instead; the council fell back to
the files' dates without a word. Now the review shows the refusal, and the
council's verdict carries a notice the person reads (and the seats see it
in the evidence). The release notes said so before it was true.

**The final kill.** It went to frozen pids and group numbers without
looking again; a frozen process can be killed by another of the jail and
its pid reused. Now each signal checks the pid and start time just before,
and a frozen group's members are killed one by one, never by the group's
number.

**Still open.** The review's revert checks the file and resolves its
folder, then writes: a folder on the way swapped for a link in between
could still carry that write elsewhere (not measured). Copying a Files
panel item to the clipboard hands Finder a path it reads later. The app's
git no longer reads the person's global configuration, so a repository's
git-lfs filter from there is not applied (its files whose dates changed
show as changed) and files ignored only by the global excludes file show
as new, which the council reads and sends to its seats. Trust in the
reaper rests on `sandbox_check`, a private interface.

## Addendum 2026-11-03: the person's ignores, secret files, and the revert's write

Two points the addendum above left open, closed in the same lot.

**The person's global excludes (a regression of this lot).** The app's git
stopped reading the person's global configuration, so a file ignored only
by their global excludes (an `.env`) showed as new, and the council read
it and sent it to its seats. Two independent layers now:

- The app's git reads the person's excludes file again, as a list of
  patterns. Its path is found without running git on the global
  configuration: `core.excludesFile` read as text from
  `$XDG_CONFIG_HOME/git/config`, then `~/.gitconfig` (the later wins),
  each `[include] path` followed as text, `~/` expanded; otherwise the
  default `$XDG_CONFIG_HOME/git/ignore`. It is passed as the command's
  `core.excludesFile`, and git's profile may read that file and no other.
  What cannot be resolved this way is said, not guessed: an
  `[includeIf]` (it depends on the repository) is not followed, and a
  relative path or `~user` is not resolved; then the default applies.
- Whatever git says, the council and the review never send a secret
  file's content: `path_confinement::SECRET_FILE_PATTERNS` (`.env`,
  `.env.*`, `*.pem`, `*.key`, `id_rsa*`, `id_ed25519*`, `*.p12`, `.npmrc`,
  `.pypirc`, `.netrc`, `credentials*`) and anything in a credential
  folder (`.ssh`, `.aws`...). The council leaves them out of its diff and
  its stat (git pathspecs built from the same list) and names them
  "content not sent: sensitive file"; the review lists them with no diff.
  The list lives in one place, with the Files panel's, for later reuse.

**The revert's write.** The code review's revert checked the file and its
folder, then wrote through paths: a folder on the way replaced by a link
in between would have carried the write elsewhere. It now writes the way a
confined read reads (`confined_read::write_beneath`): every folder on the
way opened without following a link (made when missing), the bytes written
to a new file beside the target, renamed over it within that folder; a
link at the name or on the way refuses the write. Removing a file goes the
same way. Tested with a folder replaced by a link between the checks and
the write: nothing lands outside.

What stays open is unchanged otherwise: the clipboard hands Finder a path,
the network rule names no address, launchd's private protocol, no jail on
Windows, and `sandbox_check` is a private interface.

## Addendum 2026-11-03: the re-audit (one list, one deadline, a strict barrier)

The re-audit (7.5/10) found no escape and no read of a file the jail
cannot read, confirmed D1 to D8, and left four points, closed here.

**One list of secret files.** `is_secret_file` checked the new patterns
but not the exact names and suffixes kept beside them in the same file, so
the council still sent `id_ecdsa`, `id_dsa`, `secrets.json`,
`.git-credentials`, `*.pfx`. `SECRET_FILE_PATTERNS` is now the only list,
for the council, the review, their git pathspecs and the Files panel, with
`*.env`, `.env-*`, `*.jks`, `*.ppk`, `*.keystore`, `.pgpass`, `secrets.*`
and `*service-account.json` added, compared without case (the file systems
of macOS and Windows do not tell case apart). `*.lock` is not a secret and
stays a Files panel lock only. These files are recognized by their name
only: a secret copied or hard-linked under a plain name in the working
folder is not recognized, and its content is read like any other file's.

**One deadline for git and its pipes.** The time limit covered git's exit
but not its pipes: a process git started that kept stdout open made a call
last as long as that process (6 s for a 1 s limit, measured by the
re-audit). Now one deadline covers both; past it, git's process group is
killed and the pipes are not waited on.

**The person's configuration read confined.** The person's git
configuration files were read with a plain read on every git call: a named
pipe they include would have blocked it. They are now read through the
confined reader (a regular file of a bounded size; a pipe answers at once),
after resolving the path (the person's `~/.gitconfig` may be a link to
their dotfiles, and the jail cannot write it), and the excludes file is
found once per start.

**The reaper's barrier strict again.** To let `jailed_git` stop its own
git in tests, the barrier had been widened to any process descending from
the test process. That is withdrawn: the barrier again lets through only
what the test registered. A separate entry, `killpg_child`, takes the
`Child` the caller spawned and holds and signals that child's own process
group and nothing else; `jailed_git` uses it for its time limit, the
reaper never does.

## Addendum 2026-11-04: three points of the security review

An automated security review of the pushed branch found three medium
points; the auditor confirmed the first and the third as medium, the
second as low. All three are closed at their cause.

**A task bound to a conversation the jail forged.** A task whose
conversation was not bound yet was matched by title and start time, in
the jail's home first, then in the shared one. The jail can read an
unrestricted conversation's title and start in the shared `state.db`, and
write in its own home a conversation with the same title and time: the app
bound the unrestricted task to it. Now a task is matched in the home of
the mode it was created in and only there; the app records that mode
(`hermes-task-homes.json`, beside the conversations' record, written by
the app alone) when the caller states it (`unrestricted` on task
creation). A task whose mode the app does not know (every task made
before this record) is matched in the shared home only, which only
processes outside the jail write, never in the jail's: a task created in
the jail and never bound stays unbound, which is safe. Tested with that
exact case: the real conversation in the shared home and its forged copy in
the jail's, same title, same time; the task gets the real one.

**Git's check failed open.** When `git config --list` failed (a
configuration git cannot read or parse), the folder was taken as safe.
It is now refused, with the message the person already reads.

**A local MCP server vouched for itself.** For a sign-in run from the
jail, the configured server is often a loopback or private address, and
its own origin vouched for itself: a jailed process listening on that
port could answer as the server and have the browser open an address of
its choosing. Two layers now. For a sign-in run from the jail, a server
that is local by its text or by any address it resolves to vouches for
nothing (neither itself nor what its metadata declares): the address is
shown to the person. And the jail's profile refuses to listen
(`network-bind`) anywhere but on its own unix sockets and the runtime's
dashboard port. Measured: `(deny network-bind)` followed by an allow by
port keeps that port alone, while a `(local ip "*:*")` deny also refuses
the allowed port; a unix socket needs its own allow; outbound HTTPS and
Python's multiprocessing are unaffected; with nothing bound, nothing comes
in, so no `network-inbound` rule is needed.

**And two secret names** (the auditor's): `*.tfvars` and `.htpasswd`.

**And the reaper on a loaded or different machine (CI, #479).** Two mark
sweeps found their carrier on the CI runner and stopped nothing. The cause,
measured locally: in its first milliseconds a process spawned by
`sandbox-exec` is not under the jail yet (the profile is applied after the
process starts, then a shim execs into its program, under the same pid and
start time), and the sweep kept its first "no" for the whole sweep. On the
runner the mark was visible in that window, so the sweep asked then, and
never again. A "no" about a process younger than a second is now asked
again on the next pass; a settled process's "no" is kept, so passes stay
fast enough for a process that forks in a loop. A second defect, found on
the way and not the CI's cause (the failing sweep lasted well under the
deadline): a pass that outlasted the five-second deadline (a loaded
machine) ended the sweep before freezing what it had found. The deadline
is now checked after the pass's finds are frozen: it makes a sweep
shorter, never more permissive. Both have a deterministic test, proved by
mutation.


## Addendum 2026-11-06: the merge with the code plan

The code plan (ADR-0122 to ADR-0126) ran its own jail, built before this
ADR: the home a write root, `config.yaml`, `.env`, the guard's ledger and
the plugins denied by name (ADR-0125, F2), and the toolchains denied by
name. At the merge this ADR's jail governs both the app's sandboxed runtime
and the code CLI's (`hermes_bridge/headless.rs`), and nothing of the old
profile survives but what the new one did not have:

- **Toolchains.** `~/.cargo/bin`, `~/.rustup` (and `$CARGO_HOME/bin`,
  `$RUSTUP_HOME`) are denied by name after every grant, a working folder
  that spans them included (ADR-0125).
- **The code service.** Its two loopback ports (the `subrosa_code`
  plugin's, the structural tools' server's) are among the ports the jail
  may connect to (H2), as the proxy's are. They answer only a token handed
  to the runtime through an inherited pipe.
- **The code CLI.** Its runtime gets the sandboxed profile over its own
  home, with the whole data folder closed (the app's runtime and two homes,
  the timeline's stores and git views, the CLI's own profile and scripts)
  and only its home's working state reopened; its own dashboard port the
  only one it listens on; its own temp folder, mark and session; the
  reaper at shutdown; a plan run's folder denied last. Its `config.yaml`,
  `SOUL.md` and plugins are written new (`write_owned`), and its home is
  laid out by `home_prep::prepare`. F2 is subsumed: the closed home covers
  every file it named.
- **Plugins.** The app's two plugin folders (`subrosa_guard`,
  `subrosa_code`) are made exactly their files at each start: anything
  else in them goes first, `__pycache__` included (a bytecode file compiled
  unchecked is loaded without its source, and the jail could write there
  before this ADR). The first start's set-aside leaves both alone.

What was weighed and kept as this ADR has it:

- **The language servers.** The code plan installed them under the jail
  into `$HERMES_HOME/lsp/`. Reopening `lsp/` would have kept that for
  sandboxed sessions and the CLI, but this ADR lists `lsp/` among what the
  jail never writes and accepts that the servers' self-install fails in a
  sandboxed session. Kept closed: the preinstall does not run under the
  jail, the servers on the person's `PATH` serve, and the TypeScript
  launcher the app writes is now one per home, so the unrestricted
  runtime's never points into the sandboxed home. Installing them from
  outside the jail, with a trusted `npm`, is a follow-up.
- **Git on the working folder.** The review and the council kept the code
  plan's reads rather than `jailed_git`: the review's git runs in a view of
  the app's own (`code::repo_git::View`: its configuration, `HEAD` and
  index the app's, `GIT_ATTR_SOURCE` the empty tree, `core.hooksPath` and
  `core.attributesFile` on the null device, `GIT_WORK_TREE` forced, a 30 s
  limit, submodules never entered), so the repository's configuration is
  never read and no filter, diff driver, textconv, fsmonitor or hook it
  defines can run; the council compares the app's own captures and runs no
  git on the person's repository at all. Tested against `jailed_git`'s
  planted repositories. What `jailed_git` adds and the view's own profile
  (`repo_git_jail`) did not: a profile that refuses by default. As merged,
  the view's profile allowed by default, then refused file contents outside
  the named paths, writes outside the view and the network; it refused only
  one name of Launch Services (`launchservicesd`), and `open` still reached
  it through others (measured by the audit below). With nothing of the
  repository's configuration read, no planted setting can name a program;
  the audit's addendum below closes the rest.
- **Secret files.** The review flags them (`sensitive`, no diff); the
  council's capture leaves out what `path_confinement::is_secret_file`
  names on top of its own, wider shapes.

## Addendum 2026-11-07: the merge's security audit (D1 to D8)

An independent audit of the merge (6/10) found what follows; each point
has a test, and each fix was checked by a mutation on a copy, caught at the
first run.

- **D1, the shared home's plugins.** The set-aside spared the app's plugin
  folders of the shared home, but only the home that starts was rewritten:
  when the sandboxed home started first, a plugin planted before this ADR
  stayed, for the gateway to load outside the jail. `home_prep::prepare`
  now makes the shared home's plugin folders exactly the app's files right
  after the set-aside, whichever home starts, and so does every gateway
  start (`before_the_gateway`). `subrosa_code` is no longer spared: no
  published version wrote it. Present in 1.97.1 for `subrosa_guard`: the
  same fix is on `fix/jail-shared-plugins` for a 1.97.2, not published.
- **D2, git found on the `PATH`.** The view's and the timeline's git was
  found by `git --exec-path` on the process's `PATH`, which can hold a
  folder the jail writes (a project's `.venv/bin`); its `git` then ran
  outside every jail. It is now looked for at fixed places only
  (`/usr/bin/git`, then the Command Line Tools' and Xcode's own git,
  `/opt/homebrew/bin/git`, `/usr/local/bin/git`), each checked (a regular
  file of root or the person, written by neither group nor others, under a
  prefix no working folder can be: `/opt/homebrew` joined the refused
  working folders), found with an empty environment, within a time limit
  and under the view's profile; the real binary behind Apple's shim is
  the one run. None found, every git fails closed, and the next command
  looks again: a search that failed is not kept. Before, a failed search
  fell back to `git` on the `PATH`, Apple's shim, which asks `xcodebuild`
  at every call and cannot cache its answer under the profile: on a
  loaded machine it answered "git not found" (reported by the rewind).
- **D3, the view's profile.** It now runs git and its helpers only, reaches
  only the jail's measured list of system services (no Launch Services, no
  Apple events, no pasteboard, no window server), signals only its own
  sandbox and writes no preference. Its tests run a program written where
  git may write and a signal to a process of the test, nothing of the
  person's desktop.
- **D4, a pipe in the person's configuration.** The person's global git
  configuration and ignore file are opened with `O_NONBLOCK` and read only
  when the opened file is a regular one of at most 1 MiB: a FIFO swapped in
  after a check no longer holds the review, the council or the timeline.
- **D5, the reaper against a fork loop under load.** A group was frozen
  only through the member that had it recognized, which a loop's member
  never outlives on a loaded machine. The group is now frozen through any
  living member, in the same session as far as it was seen, that the belt
  lets through; a group's number is not reused while it has a member.
- **D6, a crashed CLI's leftovers.** The CLI records its runtime's jail
  mark and, at the next run, reaps what carries it, as the app does; a
  hang-up stops a run as `SIGTERM` does.
- **D7, the CLI's temp folder.** The CLI's jail has its own (`sr-jcli`),
  never the app's jail's `sr-jail`.
- **D8, the launcher.** Each home has its own TypeScript launcher (tested).
  In an unrestricted session that launcher runs the project's own `tsc`,
  and rust-analyzer runs its build scripts and procedural macros: the
  project's code, run by the app's tooling without an approval, as the
  unrestricted mode runs it anyway. A working folder is the person's
  project; this ADR does not make it safe to run.
- **The council and globally ignored files.** The capture records what
  changed since the bind whatever rule was written since; a file the
  person ignores everywhere, made after the bind, was therefore read into
  the evidence. Its content is now withheld and the file named
  (`capture::ignored_by_the_person`, matched against the person's ignore
  file alone, over an empty folder, so no rule the agent writes can
  withhold anything); `a_globally_ignored_file_is_not_read` is back.
- **Tests.** The measurement harness `lsp_latency_under_the_jail` is now
  `lsp_latency_in_the_jail_with_servers_installed_outside` (since this ADR
  the jail never writes `lsp/`); the view's test reads the jail's write
  roots from the real profile; the socket tests use a short folder of
  their own; `the_runtime_lives_with_its_authorizations_read_only` failed
  at the merge's gate because its harness did not lay the home out (the
  runtime then tries to write its default `SOUL.md`) nor open its
  dashboard's port, both of which the app does before a start; fixed in
  the merge commit.
- **The audit's own incident.** One of its probes wrote the person's
  pasteboard and opened an application. From now on no probe touches the
  person's desktop: a refusal is measured on a harmless operation and a
  target the test made.

## Addendum 2026-11-07: the re-audit of the merge (8.5/10)

- **R1, a gateway already running.** Rewriting the shared home's plugin
  folders does not unload what a running gateway loaded. When a start finds
  there what was not the app's (removed, or one of the app's files holding
  something else), it says so in the log and asks the shared home's gateway
  to restart once (`quarantine::ask_gateway_restart`), which the next
  runtime start does, on the shared home whichever home starts. A clean
  folder asks nothing.
- **D5, the member taken in place of the one found** is under the jail
  itself (`runs_under_the_jail`), so a group number reused once a loop
  ended is never taken for the jail's.
- **Git replaced.** The git found is kept with its identity (device,
  inode, size, modification time): one that is gone or another file now (a
  `brew upgrade git`) is looked for again, from the same list with the same
  checks, rather than failing until the app restarts.

## Addendum 2026-11-09: a fork loop on a loaded machine

Two tests of the reaper (a process that forks and exits in a loop, marked
or found only as an orphan of the jail) each failed once in a full test
suite run beside other work, never alone.

**What the measures show, and what they do not.** Run under real load
(two copies of a heavy suite and eight CPU burners beside it) without any
change, the two tests passed 51 times out of 51: the original failure was
never reproduced. The race was found by slowing each pass with a test hook
(150 ms between reading the table and freezing): without a change, the two
tests then failed 10 times out of 10. The trace of that slowed run shows a
member forking while its group was being frozen once, and thirty passes in
a row finding a new member of that group. So the fix answers a race traced
under a simulated slowdown, which the real-load failure resembles but which
was not proved to be its cause.

**An incident during the work.** An intermediate version tried to freeze
process group 88619 in several tests of the module, and the barrier
stopped it (`JAIL GATE REFUSED: the reaper would have frozen group 88619`).
The group was a fork loop from one of these test runs that had been
stopped mid-run, left as an orphan of the jail; it was not made by the
test then running, which is why the barrier refused it. It was stopped by
hand once its members were checked to be that loop. Two rules came from
it: a member that answers for its group must itself be under the jail, and
a test run of the reaper is never stopped mid-run.

**What the sweep does now.**

- **Each process is stopped as it is read**, before any question about its
  group: a stopped member forks nothing, whatever group or session it
  would move to next.
- **No number is a witness.** The one `killpg` (a group's freeze) needs
  a witness checked at the signal: a living member, let through by the
  belt, under the jail, outside the app's session, and still in that
  group (`getpgid` read just before). A group with no such member is not
  signalled. The kill at the end goes to each process frozen, by its pid
  and start time, and to each member of a frozen group that the table
  shows in it, the belt lets through and is under the jail, by its pid and
  start time checked just before the `SIGKILL`; it reads neither the
  session nor `getpgid`, and needs neither, since each target is signalled
  alone. The links that need no question need the same proof: a member of
  a frozen group counts only if it is under the jail; a child of a frozen
  process only while that pid is still the process frozen (its start
  time) and if the child is under the jail itself; what was gathered
  before the sweep only if it is still the process gathered (its start
  time) and under the jail. Without these, a pid or group number reused by
  another program after the jail's process ended would have been taken
  for the jail's (the scenario needs the pid space to wrap during a sweep;
  the checks make it impossible outside a window of a few microseconds,
  between a check and its signal, which would itself need the pid space to
  wrap whole).
- **A pass that lost a process proves nothing.** A process listed and gone
  before it could be read (`ESRCH`) leaves the pass unsure, as one that
  ended while asked about: it may have started the next member of a loop.
  Measured on this Mac: no pass in 200 met one with a build running; with
  four shell loops spawning processes nonstop, 83 passes in 200 did, which
  makes a sweep wait about 18 passes (some 0.4 s) for its four quiet ones.
  Another user's process, which cannot be read, does not count: the belt
  refuses it anyway; any other error proves nothing. A zombie is read
  apart: `proc_pidinfo` answers `ESRCH` for one too (measured on this
  test's own unreaped child), but the kernel still has its entry
  (`KERN_PROC_PID`, read for its start time and state; an error there is
  never taken for a zombie). A zombie leaves the pass that first sees it
  unsure, since it may have forked just before it ended; seen again, by
  pid and start time, it is left out, since it forks nothing more and
  every child it made is in any list read since. The runtime's own
  leader, killed with its group and reaped by the app only after the
  sweep, is such a zombie: it costs its stop one unsure pass. Counting it
  as seen from the start was tried and taken out: no test could tell the
  one pass it saved.
  - Two versions were wrong, and measured. Counting every zombie as lost
    made each stop last the whole deadline (the leader is one): a
    runtime's stop took 5.31 s calm, 5.31 s during a build and 5.34 s
    during four shell loops, against 0.33, 0.39 and 0.73 s before any of
    this work (a test timed whole, six runs each, median), and the
    reaper's tests went from 23 s to 90 s. Leaving every zombie out, as a
    security review then pointed out, let a loop's member that had just
    forked and ended make a pass quiet.
  - Leaving out the leader alone was not enough either: sampled during
    the reaper's tests, zombies whose parent the sweep had itself frozen
    (a stopped process cannot reap its child) lasted whole sweeps, and the
    tests took 57 s.
  - Now a stop is back at the level of the code before this work, and
    the regression of the first version (5.3 s) is gone: 0.34 s calm and
    0.39 s during a build, against 0.35 and 0.38 s in the same run. During
    the shell loops both scatter too widely to rank them: the code before
    this work had medians of 0.73, 0.54, 1.71 and 4.27 s over four
    series. The reaper's tests take 24 s (38 of them).
- **The pause between passes.** A pass that froze nothing waits 15 ms
  before the next only when it is quiet, or after four passes in a row
  that proved nothing and froze nothing; until then the next pass follows
  at once, while a loop's next member may be running. A pause after every
  such pass, asked for to spare the processor, was not proved harmless to
  the chase of a fork loop, so it waits for four idle passes. Measured
  with it, the three fork loops died 8 times out of 8 each, under real
  load and under the simulated slowdown.
- **Another jailed runtime still running is never frozen** for an orphan
  of the jail left in its group (its group is its leader's pid, the key of
  its mark until its teardown). The orphan itself is stopped and killed by
  its own pid, as any orphan of the jail: when one runtime stops, an
  orphan that another runtime left behind dies too, but that runtime goes
  on with its task.
- **A member gone while asked about is answered for by its group.** The
  group's list is read again, and a living member under the jail is asked
  the same question; the chase stops when the list is empty or the same
  as the previous read (so a group of the person's whose members are not
  the jail's costs two reads, not 32), at most eight chases per group and
  sweep. The group is then frozen in the same pass, its witness found
  again by the same bounded chase. Handing the member found straight to
  the freeze (stopped at once, the witness ready) was tried and taken out:
  its mutant survived, because the freeze's own chase finds the same
  living member a moment later and the pass that follows finds it in the
  frozen group, so it changed nothing a test could show.
- A group is frozen once. A first version froze it again each time a pass
  found a member running in it; alone, that re-freeze left the slowed tests
  failing 38 times out of 40, and once each member is stopped as read it
  changes nothing (the slowed tests pass 12 out of 12 with it removed), so
  it is gone.
- The test hooks are one interface (`hooks`), empty outside tests.

**Measures (2026-11-09), barrier compared at every run.** With the change,
under the slowdown, the five loop tests passed 12 out of 12 each. Taking
the stand-in out fails the test of a member gone while asked 12 out of 12;
taking the group freeze out fails the test of a loop resumed after its
group froze 12 out of 12 (and two module tests). Under real load, the two
original tests and a loop that moves to a new process group at each fork
passed 15 out of 15. Those loop tests now fail if the barrier refused a
signal aimed at anything but the loop (a group whose witness was in the
loop's session or the runtime's): a stray target is a failure, not a
note. Sixteen mutants were then run on the committed code, one per
check: the witness under the jail at its three places, `getpgid`, the
app's session, the belt at the freeze, the parent's start time and the
child under the jail, the gathered start time and under the jail, a lost
process, another live runtime's group, the chase's end, the stand-in, the
stop as read, and a freeze aimed one group off (which the loop test turns
red). All sixteen were caught (logs kept with the work); the hand-off
that survived a first campaign was removed before.

**A pair that resumes each other (fifth pass, 2026-11-10).** The jail's
profile lets its processes signal each other (`target same-sandbox`), so
a process the sweep froze could be resumed by a peer (`SIGCONT`), and the
sweep never read a frozen one again: two processes resuming each other,
one forking all the while, kept every pass busy to the deadline, and what
they forked during the kill outlived the sweep. Now:
- A frozen process read again and not stopped (its state is not `SSTOP`)
  is stopped again, and the pass proves nothing.
- A sweep runs in rounds: freeze until quiet, kill, then look again, since
  what a peer resumed may have forked during the kill. A round that froze
  nothing and ended quiet ends the sweep; one its deadline ended without a
  quiet pass proves nothing, and the next round looks again (a first
  version ended the sweep there too: its test, a loop whose first round is
  cut after one pass, caught it once among the module's tests). After a
  round that ended quiet, one quiet pass is enough. Past two more rounds
  (2 s each), one last pass only looks: what still runs is written to the
  log and returned as the sweep's failure (`Swept`). That return alone
  changed nothing, its callers ignoring it, until the sixth pass below.
- Narrowing the profile's signal rule was measured and refused. Under
  `target children`, and under `target pgrp`, a `pkill` of a development
  server that an earlier command started (in a session of its own, as
  each command runs) is refused (`Operation not permitted`), and under
  `pgrp` so is a timeout's stop of a child in its own session; `kill %1`,
  `wait` and job control still work under both. An agent that cannot stop
  the server it started is broken, so the rule stays.
- Proved one by one: a frozen process read running is stopped again and
  its pass is not quiet, one read stopped is left alone (read on a table of
  a real process, nothing signalled); what runs after a round's kill (an
  orphan of the jail started from a test hook right after it) dies in the
  next round; a round that froze nothing ends the sweep only if it ended
  quiet (`after_round`); an orphan of the jail the barrier may not signal
  survives every round, and the sweep returns it as its failure.
- Measured (2026-11-10), under real load (two copies of a heavy suite and
  eight CPU burners), 8 runs out of 8 each: the pair (A and B each in a
  group of their own, B forking a child every 5 ms) dies with the runtime,
  on a calm machine and under the simulated slowdown; a loop whose first
  round is cut after one pass dies; the paced `setsid` loop below dies too;
  and the two original loops still do. A first version of the pair's test
  also required its round to end before a deadline; run among the module's
  other tests, which keep starting and ending processes (passes then prove
  nothing), it once did not, so the time is not asserted. The rounds cost
  a normal stop nothing measurable: 0.34 s calm and 0.36 s during a
  build, against 0.34 and 0.37 s for the code before this work in the
  same run.

**A failure kept, and swept again (sixth pass, 2026-11-10).** The fifth
pass returned a failed sweep, but every caller dropped it, and the
runtime's ownership record, which holds its mark, was removed once its
leader was reaped: a later sweep has a later floor, and the belt refuses
anything older, so a survivor was never aimed at again. Now:
- A failed sweep keeps its mark and what it left running, by pid and start
  time, in a file beside the ownership records
  (`jail-marks-to-sweep-again.json`). Before any jailed spawn (a runtime,
  a one-off reader, a sign-in: each makes a mark first), the kept marks are
  swept again, each with its own floor; one swept clean is forgotten, one
  that fails again is kept. A kept mark never stops a spawn, nor the app's
  start; the cost is a sweep's time before that spawn, only while a mark
  is kept.
- The person is told once per run of the app, in one sentence, through
  `t()`: "A process started by a sandboxed session could not be stopped.
  Sub Rosa will try again at the next start." (a banner where the app
  opens; the French says "session en bac à sable", the app's word for a
  sandboxed session).
- The last look proves the jail quiet, or the sweep fails: a look that met
  a process gone before it could be read looks again, three times at most,
  and one that still proves nothing is a failure (it used to pass).
- Proved: a failed sweep (an orphan of the jail the barrier may not
  signal) keeps its mark, and once the test's harness registers that
  orphan, the next `new_mark` sweeps it and forgets the mark; the last
  look's verdict is a pure function, tested; the test of what the rounds
  leave also fails if the barrier refused a signal aimed at anything but
  its orphan.
- A pair that resumes each other in tight loops (each in a group of its
  own) dies with the runtime: 5 stops out of 5 took 0.66 to 0.79 s on a
  calm machine, and 1.8 to 6.5 s under the simulated slowdown, where some
  rounds run to their deadline and the pair dies at the kill.
- The whole-stop tests of the pairs, the asymmetric one as the symmetric
  one, pass without the stop again and without the rounds too (their
  mutants survived them in the fifth pass): the pairs die at the kill.
  What proves those mechanisms are the tests on one pass, on a round's
  verdict and on what runs after a kill.
- The barrier keeps pids and sessions without their start times. A number
  the setsid bench registered could be reused by another program only if
  the pid space (about 99,000 numbers, given out in turn) wrapped during
  the bench's few seconds, while it forks a few hundred processes; the
  reaper would also have to aim at it, which only a mutant does. The
  barrier, frozen and compared at every run, is left as it is.

**Kept marks, per installation and bounded (seventh pass, 2026-11-10).**
- The kept marks' file sits in the app's config folder, shared by the
  installed app and every development build, while the jail's marker
  depends on the executable's path: an installation sweeping another's
  mark could not see its survivors, and would have forgotten the mark as
  clean. Each kept mark now records the marker of the installation that
  kept it; another installation (and a mark kept before the marker was
  recorded) leaves it as it is, for its own installation to sweep.
- The kept marks were swept again synchronously in the async start of a
  runtime, up to some 9 s per spawn while a mark kept failing. Now the
  sweep runs on a thread of its own, one at a time, and a jailed spawn
  waits for it 500 ms at most (it goes on past that): measured, a spawn
  that swept a kept mark clean waited under that bound. A mark that fails
  again waits 60 s before its next sweep, then twice as long each time
  (the eighth pass below caps that wait and gives no mark up).
- A kept marks' file that cannot be parsed is told in the log, set apart
  (`.corrupt-<time>`) and the person told; a new file starts. It used to
  stop every kept mark, silently.
- What stays open: a process tree that outlives the three rounds of a
  sweep (a hydra whose heads keep remaking a forking pair, say) survives
  that sweep; its mark is kept, and the next jailed spawn sweeps it again.
  That recovery is proved by a deterministic test, on an orphan the test
  barrier holds back, then lets go. A real bounded hydra was not built in
  the test bench: whether one can outlive three rounds there was not
  measured. One that keeps outliving its sweeps is swept again at growing
  intervals, at most thirty minutes apart, and at each start of the app.

**No kept mark given up (eighth pass, 2026-11-11).** A security review of
the seventh pass found two ways a kept mark was dropped in silence.
- Past five failures a mark was set aside and never swept again. Now the
  wait between two sweeps again doubles from a minute up to thirty and
  stays there; past five failures the log says the mark keeps failing,
  and it is still swept. The first jailed spawn of each run of the app
  sweeps every kept mark of its installation, due or not. The person keeps
  the notice that a process could not be stopped. No jailed spawn is
  refused because of a kept mark: refusing would stop the person's work
  for a process they cannot see, and each spawn's sweep again is what has
  a chance to end it.
- A mark kept before the marker was recorded had none and was skipped by
  every installation, forever. It may be another installation's, whose
  survivors this one cannot see: sweeping it with this marker and
  forgetting it on a clean result would drop it while its process lives
  (a first version did, and a security review caught it). Now it is
  forgotten only once every process it left (pid and start time) is gone,
  read from the process table without a signal. Those still there are
  swept with this installation's marker, under the same belt and the same
  question of being under this jail, so the sweep can aim at nothing else;
  while any of them lives, the mark is kept, waits the capped time and
  keeps the notice, and it takes this marker only if one of them runs
  under this jail.
- Proved: the wait's cap (a pure function, tested); a mark not due left
  by an ordinary sweep and swept by the run's first; a mark failing past
  five failures kept, with the capped wait; a mark without a marker whose
  processes are all gone forgotten, one whose process runs outside this
  jail kept without a marker (the process left alone), and one whose
  process runs under this jail kept with this installation's marker.

**The sweep again's thread, the file's lock, the app's start (ninth pass,
2026-11-11).**
- If the thread that sweeps the kept marks again panicked, the flag that
  keeps that sweep one at a time was never reset, and no sweep again ran
  for the rest of the run, silently. A guard held by the thread resets it
  however the thread ends, and a panic is told in the log. In the tests,
  the barrier is each thread's own: what the sweep again's thread signals
  is now copied out when it ends (with whether it panicked), and the test
  of a kept mark swept again requires every one of those signals to have
  been sent (aimed at what the test made) and no panic.
- The installed app and a development build may write the kept marks'
  file at once and lose an entry. Each read-modify-write now holds an
  exclusive `flock` on a file beside it, waited for two seconds at most;
  a failed sweep's mark that cannot get it waits in memory and goes in
  with the next write that does, never lost.
- That lock must never be what stops a sweep: a security review saw that
  a jailed process could hold it (reads are open in the app's folder, and
  `flock` needs only a read; measured with the jail's profile: it opened
  and locked both the file and its lock), so the sweep again would have
  given up at the choice of a process it should stop. Now a sweep again
  that cannot get the lock reads the file without it (whole: every write
  replaces it at once) and sweeps the processes all the same; only its
  write waits, in memory, for the next pass that gets the lock. The lock
  held elsewhere three times in a row is told in the log, and the person
  told. And the jail's profile refuses to read or write the kept marks'
  file, its lock, a write in progress and a file set apart, wherever they
  are (by their name): measured, the jail can no longer open or lock
  them, nor reach the lock through a hard link of its own (refused).
- "At each start of the app" meant the first jailed spawn of the run. The
  kept marks are now also swept again, on their own thread and not waited
  for, when the app starts with the record of a runtime an earlier run
  left (`reap_an_earlier_run`), before any spawn. A start without such a
  record and without a jailed spawn still sweeps nothing again: there is
  then no runtime whose leftovers could need it before the next jailed
  spawn, which sweeps every kept mark, due or not.
- A mark kept before the marker was recorded was forgotten without a
  sweep once every process it recorded was gone; a process gone may have
  left children under this jail. It is now always swept with this marker
  (the belt and the question of being under this jail bound it), and
  forgotten only when that sweep is clean and none of its recorded
  processes lives; the survivors a failed sweep returns are merged into
  it. (A security review caught it.)
- The kept marks' handling moved, as is, into a module of its own
  (`jail_reaper_kept.rs`).
- Proved: a sweep again that panics lets the next one run; a mark kept
  while the file is held waits, then goes in, not lost; a lock held
  elsewhere does not keep a kept mark's survivor alive; the jail neither
  reads nor locks the kept marks (a kernel test under its profile); a mark
  without a marker whose recorded process is gone is swept, its child
  merged into it, and forgotten only once that child is dead.

**What stays open.** A loop whose every member leaves its group at each
fork is caught only by the per-process stop; for `setpgid` it was
measured (above). For `setsid`, a test now runs one: each member tells the
test's harness its pid (from its parent's session, already registered),
then its new session, and waits for the harness's answer after each before
forking, so the harness, never the code under test, fills the barrier's
list, and any refused signal aimed outside what the loop reported fails
the test. The loop is slower than a free one (each fork waits for two
answers). A bench where a free `setsid` loop can run would need a macOS
user of its own, made by the person, whose processes the kernel forbids
anyone else to signal. Registering each new session as the sweep met it
was refused: the code under test would then fill the barrier's list, and
a mutant of its reading could register, then signal, a process of the
person's. Past the deadline, a loop never stopped survives, and the sweep
says so. A survivor keeps the jail and none of the app's grants.

## Addendum 2026-11-09: the jail reads no secret file of the agent's

Lot C3.5's third pass (ADR-0126, addendum of the same date) moves the
boundary of secret files from the code rules' prediction into this
profile. After the person's credential stores, a new section refuses
`file-read-data`, `file-link`, `file-clone` and `file-write-unlink` on the
agent's secret files (`.env` and its kin, keys, credentials, by the
agent's table of names, case-blind regexes) under the person's home and
the working folder, with three exceptions in the same section: a public
key, source code and a template (outside a credential folder), and a file
the person's code rules name exactly (`allow secret_file "<path>"`, read
from the rules file beside the runtime's home at each spawn). The
runtime's own home, its installation and the shared home are outside the
section: the runtime's `.env` stays its own. The credential stores'
section comes after it and still wins.

`file-read-metadata` stays open: a secret's name is not its content, and
`ls`, `git status` and every program that stats a folder keep working.
Measured under `sandbox-exec` (`sandbox_profile_tests`): the corpus refused
and allowed as the table says, links followed to their target, a clone, a
hard link, a rename and a removal refused, `rg` and `grep -r` going on
past each refused file, `git add -A` failing (said by git) only when a
secret is neither ignored nor tracked.

## Addendum 2026-11-10: a secret's folder, its other names, and writes (fourth pass)

The third audit of lot C3.5 (7/10) found the section above protecting
names of files, not folders: a credential folder of the project (`.ssh`,
`.kube`) could be renamed, and its files read under a plain path. The
section's reach also left out places the jail may write. The addendum of
2026-11-09 above said "never read, linked, cloned, renamed or removed";
that was false for a credential folder, and is corrected here.

- **A folder whose name makes its files secrets** (a credential folder,
  `.config` and `.config/gh`, `.config/gcloud` on the way to a known file;
  `secret_names::is_secret_container`) is never renamed, linked, cloned or
  removed (`file-write-unlink`, `file-link`, `file-clone`, the folder
  itself, case-blind). Swapping it with `renamex_np` is refused the same
  way. Any other folder that holds secrets may move: its secrets' names go
  with it, and they stay refused wherever they land.
- **Wherever the jail may write is in the section's reach**: the home, the
  working folder, the jail's temp folder (outside the home in production,
  under the app's `TMPDIR`), the reader's answer folder, and the parts of
  the runtime's home it may write (its state folders, and anything beneath
  the name of one of its state files). Before, a folder holding `.env`
  moved to the temp folder or into `sessions/` was out of reach, and read.
- **A secret is never written over.** `file-write-data` joins the refused
  operations: `: > .env`, `>>`, an editor's save. The person's exact name
  (`allow secret_file`) reopens reading and writing alike.
- **No `allow` after the refusal.** The exceptions (a public key, source
  code, a template, the person's exact names) are now left out of the
  refusal itself (`require-not`). The third pass wrote them as an `allow`
  after it, which granted `file-write-unlink` and `file-link` on every
  public key, source file or `.txt` of the home, beyond every write grant:
  a removal of `~/Documents/notes.txt` the jail's write rules never gave.
  Found while writing this pass, held by a test under the real kernel.
- **A secret's other names made before the run** (hard links) are refused
  by name: at each spawn the working folder is walked (again only when a
  secret has more than one name) and, when a secret of the folder or a file
  of the home's credential folders has a name not found there, the home is
  walked (its `Library` aside), within four seconds in all
  (`secret_index::aliases`). A name not found in time is said in the log.
  Every folder on the way to such a name, inside the reach, is never
  renamed, swapped or cloned (`file-write-unlink`, `file-link`,
  `file-clone` by literal): moved, the name would be another plain path.

Measured under `sandbox-exec` (`the_kernel_holds_secrets_whose_folder_moves`):
see ADR-0126's addendum of 2026-11-10 for the figures.

## Addendum 2026-11-10: what the search for a secret's other names leaves out (D5)

The other names of a secret (hard links made before the run) are looked
for in the working folder, then, when one is missing, in the home within
four seconds. Left out, and so not refused by name:

- the home's `Library` (skipped: it is large, and holds the app's data);
- another volume, and any folder outside the home (`/tmp`, `/Users/Shared`);
- a name found after the four seconds;
- an other name of a secret of another project of the home: only the
  working folder's secrets and the files of the home's credential folders
  are the ones whose names are looked for.

A secret's name itself is refused wherever the jail may read or write.
Making a new hard link is refused during the run (`file-link`).

## Addendum 2026-11-10: the key of the served values (C3.5, sixth pass)

The profile refuses the jail every operation on the key of the served
values' prints (`code-secret-values-key`, in the folder above the runtime's
home, beside the marks): `(deny file-read* file-write* (literal …))`. Its
name is outside the agent's table of secret names on purpose, so this rule
alone holds it (`the_kernel_keeps_the_key_of_the_served_values`). The same
test records that another home's store of conversations stays readable to
the jail: the prints are therefore not bound to a home (ADR-0126, addendum
of the same date).

## Addendum 2026-11-12: two runs of one installation (tenth pass)

**What failed.** A full suite on a loaded machine (`gate-load9`) failed
twice in the fork-loop tests: the barrier refused to freeze "pid 29783,
comm Python", then "pid 31377, comm sleep", neither made by the test.
Nothing was sent. Five runs of the reaper's module and a second full suite
were clean.

**What it was, proved.** `gather` and the sweep's question took every
orphan of the jail, whichever run had left it; the belt's floor spared only
what started before the swept spawn. A deterministic test, under the
barrier, ran two runs of one installation: A, still running, with two
detached orphans (one carrying A's mark, one with no environment), and B,
stopped as the app stops it. On the code before this addendum, B's stop
aimed `SIGSTOP` at both of A's orphans, each "gathered: an orphan of the
jail" then "asked: an orphan of the jail" (the reasons the tests now
record for every process a sweep takes, `taken`). The barrier refused
them; in the app they would have been frozen, then killed. **This was a
defect of the app, not only of the tests:** stopping one runtime, or the
end of a one-off reader (`reap_jailed_orphans`), killed what another live
run had left in the background after it, a development server for one. The
rule that spares a live runtime (`live_runtime`: a group whose leader is a
live runtime is never frozen whole; the start sweep spares what a live
runtime's jailed processes started while their parent links lead to the
app) never covered such an orphan: its parent is launchd.

Between lots, the same hole was wide open in the tests: their profile
(`jail_like`) allowed every service name but the canary, so a process under
any lot's test jail answered as every test binary's jail, whatever its
marker; and two lots building into one target folder run one executable
path, so one marker. The processes refused in `gate-load9` were most likely
another lot's (its `make verify` ran from 22:31 to past 22:46, the gate's
suite from 22:37 to 22:46); they are gone, so that last step is not proved.

**The identity of a run.** It is the mark (`SUBROSA_JAIL_MARK`), already
set at each jailed spawn and inherited by every descendant that keeps its
environment, read by `KERN_PROCARGS2` (allowed for a process of the same
user); a second variable would say the same thing. Which runs are alive is
read in the app's state only (`RUNS`: a runtime or a one-off reader from
its mark's making until its end; the runtime's stop, `reap_mark` and
`reap_jailed_orphans` end it, unconditionally), never in what jailed
processes carry. A sweep fails closed (`Runs`): an orphan carrying the
swept mark is its own; one carrying the mark of another live run is
spared; every other one (no mark, an unreadable one, one of no run, one of
a run that ended) is the stop's that finds it, as before this addendum.
`reap_mark` still takes no orphan, and `reap_jailed_orphans` takes no
process that is not an orphan (a live runtime's own processes, see above).

A first version of this pass spared an orphan without identity while
another run born before it was running, and held a run alive while
something under the jail carried its mark. A security review refused both:
the variable is the jailed process's own, so erasing it, or keeping a dead
run's mark, would have spared it. Both are gone.

**The bounded limit.** The identity is a value the process controls. All
it can do with it is pass for another live run: forging a live run's mark
spares it from the other runs' stops until that run stops, and the last
live run's stop takes it in any case. Erasing the variable, or carrying a
mark of no live run, only makes it any stop's. Measured: an Apple
program's environment cannot be read from another process (`/bin/sleep`
reads as having none), so such an orphan has no identity and is the stop's
that finds it; a live run's detached Apple program (`sleep`, `sh`) is not
protected by this addendum, a server it starts through Python or Node is.
The filter only narrows what a sweep takes: no value makes a sweep aim at
another process.

**Tests.** The tests' jail allows this binary's marker only (every other
`xyz.carpediem.subrosa.jail.*` refused), and in tests the marker is the
process's own (the executable's path and the pid), so two lots testing at
once never see each other's processes. Inside one binary, each test's runs
have their own marks, and the identity rule keeps them apart; a per-test
marker would need a thread-local that the sweep again's own threads do not
see. New tests (`tests::runs`): a live run's own orphan is spared by
another run's stop; the stopped run's own orphan dies while another run
lives; an orphan without a mark is killed; one carrying a dead run's mark,
or a made-up one, is killed; one forging a live run's mark is spared, then
dies with that run's stop; another lot's test jail is not this binary's.

## Addendum 2026-11-12: a run is what its profile names (eleventh pass)

A security review of the tenth pass found two defects; both were checked
in the code.

**D11-1, a run with no end.** `new_mark` both made a mark and entered a
live run. The developer's terminal session (B2, `jail_env_shell`) made one
that nothing ever ended: its orphans would have been spared by every stop
until the app quit. Making a mark now enters nothing. A run is entered only
where its end is certain:

| Where | Entered by | Ended by |
|---|---|---|
| a runtime's spawn (`hermes_bridge`) | `remember`, after the spawn | its stop (`doomed_with`, `run_ended`), or its leader's end (pid and start time) |
| a one-off reader (`admin_once`) | `live_run`, a guard for the call | the guard's drop, whatever path leaves the call; its sweeps too |
| the code CLI's runtime (`headless`) | `remember`, after the spawn | its shutdown (`kill_process_group`), or its leader's end |
| a sandboxed sign-in | `live_run` in its blocking closure | the guard's drop |
| the terminal session (B2) | nothing | (no run) |

Nobody can end B2's run: the terminal is the person's, and the app does
not see it close. So it is not a run: it is launched naming none, and its
orphans are the stop's that finds them, as a dead run's. What it costs the
developer: a process left in the background from that terminal (a server
started with `&`, then detached) dies at the next stop of any jailed run
(a runtime's stop, the end of a one-off reader). A test compares every
place that enters a run with this table (`every_entered_run_has_an_end`).

**D11-2, an identity the process wrote.** The tenth pass read a process's
run in its environment, which the process controls: an orphan could copy a
live neighbour's mark and outlive its own run's stop. The run is now in the
profile. Each jailed launch passes `sandbox-exec -D
SUBROSA_JAIL_RUN=<installation marker>.run.<mark>`, and the profile allows
the look-up of that one service name, which nothing holds
(`(if (param "SUBROSA_JAIL_RUN") (allow mach-lookup (global-name (param
"SUBROSA_JAIL_RUN"))))`). A process's run is the kernel's answer for each
live run's name (`may_look_up`, the question `runs_under_the_jail` already
asks). A stop takes an orphan when its profile names the stopped run;
spares it when it names another live run; takes it otherwise. The variable
stays as a hint in the log and decides nothing.

Measured on macOS 26, with real profiles:
1. The answer is right for the run's name on `/bin/sleep`, `sh`, `python`,
   and a `/bin/sleep` two forks away in a session of its own; and with the
   jail's own profile (`the_jails_profile_names_the_run_it_was_launched_for`).
2. A process of one run is refused another run's name.
3. An unsandboxed process, and a profile that allows everything, answer
   yes to any name, the canary included: `runs_under_the_jail` already sets
   both apart (the sandbox check, the canary), so neither is ever an
   orphan of the jail.
4. Cost: 1.2 to 1.6 microseconds a call; one call per orphan for the
   stopped run, then one per other live run.
5. The profile is not built per launch (the runtime's at each runtime
   start, the reader's shared by every one-off), and need not be: the run
   is a parameter of the launch, so nothing is built or written per run.
   A profile without the parameter (the terminal session) names no run;
   one that requires it would refuse to start ("invalid data type of
   global-name filter"), measured.
6. A jailed process cannot take another profile: `sandbox-exec` from
   inside a sandbox fails (`sandbox_apply: Operation not permitted`).

**The forgery limit is gone.** A process can neither add nor remove a rule
of its profile, so it cannot pass for another run. What remains: a run's
own processes are spared by other stops while it lives, and its leader's
end or its stop ends that.

**Refused as defence in depth: denying `process-info*` on other
processes.** Measured with `(deny process-info* (target others))`: `ps`
and `top` cannot even start ("Operation not permitted"), `pgrep` and
`lsof` find nothing. The agent's ordinary tools would break; the profile
does not take it.

## Addendum 2026-11-12: which runs live, read at each decision (twelfth pass)

Audit 8 proved a race, five times out of five: run B's sweep starts, run
A is entered 100 ms later and leaves a `/bin/sleep` detached, and B's sweep
aims at it. Two faults added up.

**R8-1.** Which runs lived was read once, when a sweep began (`Runs::now`
kept the list), and a runtime's run was entered only after its spawn
(`remember`), while `new_mark` starts the sweep again of the kept marks
before it. Both are corrected.
- A run is entered before its launch: `spawn_in_run` enters it, then
  spawns; the guard it gives back (`LiveRun`) ends the run if dropped on
  any path (a failed spawn, an early return, a panic). A runtime gives the
  guard its leader once spawned (`led_by`): the run then lives while that
  leader does, until its stop. A one-off launch keeps the guard for its
  call. This also closes R8-2, the window between `spawn` and `remember`:
  there is none, the run is entered first.
- `owns` reads `RUNS` under its lock at each decision (`live_runs_but`):
  a lock, a filter over a handful of entries, one start-time read per
  runtime's leader, then 1.2 to 1.6 microseconds per other live run's
  look-up (measured in the eleventh pass). A copy per pass would not do: the
  trial enters A during a pass.
- What remains between a decision and its signal: nothing for a live run.
  A run is entered before any process of it exists, so a process found
  belongs to a run that was already entered when it was asked about; a run
  that ends meanwhile only makes its processes the stop's, as decided. The
  freeze precedes the kill, a frozen process starts nothing, and every
  signal checks the pid's start time first.

Tests: audit 8's trial (`a_run_entered_during_another_runs_sweep_is_spared`)
and a runtime stopped while another starts slowly, 1.5 s between its spawn
and the rest of its start
(`a_runtime_stopped_while_another_starts_spares_the_new_one`).

**R8-3.** The run tests sweep with the barrier noting, since another test's
jailed orphan is any stop's. Each noted signal must now aim at what the
test expects, or at a process the test proves is under its binary's jail
(the same process as when aimed at, answering to the jail's marker);
anything else fails the test (`strays`). Each stop also has an orphan
outside the jail, started after its floor, that it must never aim at.

**R8-4.** The inventory of what enters a run reads every source of the
crate (`src/`, the tests' files left out), not a list of files; a call
added in a new file fails it (`every_entered_run_has_an_end`).

**R8-5, every jailed launch.** A process is the reaper's only if its
profile allows this installation's marker, and only the jail's own profile
does (`only_the_jails_profile_names_its_marker`).

| Launch | Profile | Run | Its orphans |
|---|---|---|---|
| the runtime (`hermes_bridge`) | the jail's | entered before its spawn, led by its leader | spared by other stops while it lives |
| the code CLI's runtime (`headless`, code plan only) | the jail's | the same | the same |
| a one-off reader (`admin_once`) | the jail's (the reader's) | a guard for the call | the same while the call lasts, then any stop's |
| a sandboxed sign-in (`mcp_login`) | the jail's (the reader's) | a guard in its closure | the same |
| the terminal session (B2) | the jail's | none | any stop's |
| git on a folder the jail writes (`jailed_git`) | its own, no marker | none | never the reaper's |
| the code plan's git (`repo_git_jail`, `git_env`) | their own, no marker | none | never the reaper's |

The code plan's toolchain installs nothing under the jail (`start_preinstall`
runs its steps unjailed); its jailed harness runs in tests only.

`jailed_git` was to take a guard like a one-off reader. It does not: its
profile allows no marker, so its processes never answer as the jail, and
a guard would protect nothing. A detached `git gc` it left is neither
taken nor spared by any stop; its profile still holds it (it writes only
its own temp folder), and git's own deadline kills its group.

## Addendum 2026-11-12: a leader gone before it is led, and git's maintenance (thirteenth pass)

Audit 9 left two low points.

**R9-1, a leader gone before it is led.** `led_by` (through `remember`)
read the leader's start with `seen`, which answers nothing for a process
gone and nothing for a zombie: the run was then kept with no leader, alive
until its stop, and if no stop came its orphans would have been spared by
every other. The start is now read as a zombie's too (`zombie_started`,
the kernel's entry); a leader whose start cannot be read at all ends its
run at once, told in the log. A zombie leader reads as ended (`same_process`
refuses one), so its run is not alive either. Test:
`a_leader_gone_before_it_is_led_ends_its_run`, a leader reaped and one left
a zombie.

**R9-2, git's maintenance.** The twelfth pass wrote that git's deadline
kills the group of `jailed_git`'s processes. That does not hold for a
`git gc --auto`, which detaches (its own session) and outlives the group.
So a read never starts one: every `jailed_git` command passes
`-c gc.auto=0 -c maintenance.auto=false` (`NO_MAINTENANCE`, tested).

**The runs in a module of their own.** `RUNS`, the guard and its
`spawn_in_run`, `led_by`, `run_ended` and `live_runs_but` moved, as they
were, to `jail_reaper_runs.rs`. `jail_reaper.rs` is under the size
ceiling, with no entry of its own in the size ratchet to lower.

On the code plan, the same pass:
- `repo_git_jail` writes (the timeline's shadow repositories take
  `hash-object -w`, `update-index` and commits), so it keeps git's
  maintenance; its processes are not the reaper's either (no marker).
  `git_env`'s jailed git runs in tests only.
- The council's test of planted programs
  (`the_council_runs_nothing_the_jail_planted`) counted any connection to
  its local port as "a planted command reached the network", and failed
  once while another lot ran. The planted script now asks for a path
  proper to its repository (the test process and its temporary folder),
  and only a request for that path counts (`Planted::called`); a token in
  the request was chosen over the peer's pid (`LOCAL_PEERPID`), which would
  have to be traced back through `curl`, the planted script and git to the
  test's own processes. `only_the_planted_call_is_counted` holds both
  sides: a stranger's connection is not counted, the planted script's is.

## Addendum 2026-11-12: waits on events, and a zombie read that proved nothing (fourteenth pass)

Audit 10 left four low points.

**D10-1, the zombie's start in `remember`.** The thirteenth pass read a
zombie leader's start from the kernel's entry. It changed nothing anyone
could see: a run whose leader is a zombie is dead for every decision
(`same_process` refuses a zombie, so `live_runs_but` leaves it out),
exactly as a run ended at once. Audit 10's mutant that removed the read
survived, and no test could tell the two apart. It is removed: a leader
whose start `seen` cannot read (gone, or a zombie) ends its run at once.
`a_leader_gone_before_it_is_led_ends_its_run` stays green for both, the
leader reaped and the leader left a zombie.

**D10-3, fixed windows.** `gate-load13` failed twice on a machine at a
load of about 60: one test gave its orphan 5 s to start, another its fork
loop 2 s to report. A relaunch went green with nothing changed, which a
real regression could hide behind. Every wait of the reaper's tests for
something expected (a process started, made an orphan, jailed, ended, a
file written, a sweep again finished) now waits for that event
(`until_the_event`), with a one-minute ceiling that only keeps a broken
test from hanging: 53 such waits, in `jail_reaper_tests.rs`,
`jail_reaper_guard_tests.rs` and `jail_reaper_run_tests.rs`. A wait for
something that must NOT happen (an orphan spared) cannot wait for an
event; it keeps a fixed window, named `WATCHED` (2 s), and says so
(`ends_while_watched`, `stop_and_watch`). The reaper's own bounds (the
sweep's deadlines, the chase, `RESCAN_WAIT`) are the product's, not
waits of a test, and are unchanged. Measured: the reaper's suite passed
three times in a row from a copied test binary while another crate
(`june-api`) was built again and again with `cargo build -j2`.

**D10-2, every connection waiting.** `only_the_planted_call_is_counted`
now also lets a stranger's connection and the planted call wait together,
the stranger first, before a single `Planted::called`: one look must read
every connection waiting, not only the first. Audit 10's mutant (`if let`
in place of `while let`) survived without outside load; it is now caught
without any.

**D10-4, the timeline's store and git's maintenance.** The thirteenth pass
wrote that the store "takes `hash-object -w`, `update-index` and commits,
so it keeps git's maintenance". The store writes by plumbing, which never
starts git's automatic maintenance, and set `gc.auto=0`; but `gc.auto=0`
alone still lets a porcelain write (`git commit`) start `git maintenance
run --auto --detach` (measured by audit 10 with git 2.50.1). The store's
configuration now also sets `maintenance.auto=false`, and
`the_store_never_starts_a_maintenance` proves it: a `git commit` in the
store, traced (`GIT_TRACE2_EVENT`), starts no maintenance, while the same
commit with maintenance switched back on (in the foreground) shows the
trace sees one.

## Addendum 2026-11-15: the jail reads nothing of the app's data but what its runtime runs from (lot C4.1b)

The audit of lot C4.1 found that a jailed program could READ the app's
database, `notes.sqlite3`: the notes, their transcripts, the memories. The
profile denied writes almost everywhere and reads only of credential
stores, so the whole data folder was readable: the database, the app's
settings, its logs, the recordings, Studio's media, the code runs' stores,
the shared home. The reason it stayed open is the `june_context` MCP
server, which reads the database read only and ran inside the jail as a
child of the runtime; every command of the agent (the terminal,
`execute_code`, hooks, `!cmd`, checks) inherited the same right, since a
process tree under `sandbox-exec` shares one profile.

**Decision.**

1. **The data folder is closed to reads and writes**
   (`sandbox_profile::push_app_data`): `(deny file-read* file-write*
   (subpath <app data>))`, written right after the write jail's base and
   before every write grant that lies inside it (the runtime's state, a
   reader's answers), so those grants still win (the last matching rule
   wins); then `file-read-metadata` on the folder itself and on each folder
   between it and a read lying deeper (`hermes/` for the shared skills, the
   CLI's `code-cli/`), as literals: a `realpath`, and SQLite opening the
   runtime's `state.db`, stat each of them (measured: without it the CLI's
   runtime could not open its database), their listing stays refused; then
   the closed list of reads. No rule after it allows a read.
2. **The closed list** (`sandbox_profile::data_reads`, the only builder,
   inside the data folder only): the runtime's own home, its installation
   (`hermes-runtime/`), the built-in servers' scripts and the provider
   proxy's coordinates (`hermes-mcp/`), the skills the person installed in
   the shared home (`hermes/skills`, read only), a one-off reader's answer
   folder, and, for the shared runtime only, the Studio gallery
   (`studio-media`): the chat's media tools hand the agent the paths of what
   they made and take them back (an image to animate). A Code mode runtime
   and the reader do not read the gallery. Every jail reads the read-only
   copies of the repositories a trusted project declares as references
   (`code-references`, lot C3.3): a command cites them for the agent to
   read (found by the full suite of this lot). The CLI's: its home, the
   runtime, its `code-cli/mcp`, the references' copies.
   **The list is not empty, honestly:** the commands of the agent can still
   read what their runtime reads, because they share its profile: the
   runtime's home (`config.yaml` with the provider proxy's and the notes
   relay's tokens, `state.db` with every conversation of the sandboxed
   home, Hermes's own `memories/`), its installation, the coordinates file.
   They no longer read the notes' database, the app's settings and logs,
   the recordings, the code runs' stores and reviews, the shared
   home's state and config, the account's staging, or anything the app
   adds there later.
3. **The notes' server runs outside the jail, through the app's
   loopback** (`hermes_bridge/context_relay.rs`). Two alternatives failed:
   a profile of its own inside the jail is impossible (measured on macOS
   26: `sandbox_apply` from a process already under a non-trivial profile
   is refused, `sandbox-exec: sandbox_apply: Operation not permitted`), and
   a nested profile could only narrow the jail's anyway; letting the jail
   keep the database's file open for the server would leave it to every
   command. So the jail runs `june_context_relay.py`, which connects to the
   app's relay on the loopback and greets it with `<token> june_context`;
   the app checks the token in constant time and the name against a closed
   list of one, and runs what IT decided for that name (the interpreter,
   the script, the database, the memory switches, the proxy's
   coordinates) under a profile of its own (`hermes-context-mcp.sb`: the
   data folder closed but for the database and its side files, the scripts
   and the runtime; nothing written but devices; no connection but the
   provider proxy's port and the system log; credential stores refused),
   then carries bytes both ways; when either side ends, the server's own
   group is killed by its pid. At most eight connections at once. The
   unrestricted runtime and the gateway (no jail) keep the server as their
   child. **What the relay does not do:** tell the runtime from its
   commands. They share a sandbox, and the token is in the runtime's
   `config.yaml`, which it must read: a command can ask the server what the
   agent's own tools ask it (search the notes, read one, search the
   memories), as it could already ask the provider proxy's note routes with
   the token in the coordinates file. It cannot read the database's file.
4. **One builder of the app's profiles**, `sandbox_profile::app_jail_profile`
   (`AppJail`): the shared sandboxed runtime, a Code mode runtime of its own
   (ADR-0127 addendum of the same date), the one-off reader, and the real
   jail tests render through it.

**Measured** (`sandbox_profile_data_tests.rs`, under the kernel, a data
folder laid out as the app's with a real SQLite database):
`cat notes.sqlite3` → `Operation not permitted`; `sqlite3 notes.sqlite3
'SELECT ...'` fails and prints nothing; Python's `open()` →
`PermissionError`; the app's settings, its logs, the shared home's
`config.yaml` and the folder's listing refused; the runtime's config, its
installation, `hermes-mcp/` and the shared skills read; the database not
written. `context_relay_tests.rs`: the relay's script, run under the same
jail, returns the note searched from a server the app started; a wrong
token, a server off the list, a greeting without its space or too long run
nothing and get nothing back; a ninth connection is closed at once; the
server's own profile reads the database and refuses the settings and any
write. Under the real pinned runtime (`jail_runtime_tests`,
`the_runtime_lives_with_its_home_read_only`, the data folder closed as the
app writes it), the runtime lives (dashboard, a session, a turn of every
tool) and its terminal's `cat`, `sqlite3` and Python `open()` of the notes'
database are refused. Mutants (ADR-0127 addendum of the same date, its
campaign): the data folder's refusal removed from `push_app_data`, the
closed list widened to the whole folder, the refusal written after the
runtime's state, the relay without its token or serving any name, and the
notes' server reading all of the app's data are each killed.

## Addendum 2026-11-16: a home of its own for a Code mode runtime, every build's data closed (lot C4.1b, second pass)

The independent audit of lot C4.1b (6.4/10) found the notes' file closed
(about thirty attempts refused) but the Code mode runtime sharing the
sandboxed home: its commands read and WROTE `state.db`, every conversation
of the sandboxed side (the auditor injected a message into another chat),
`sessions/`, `config.yaml` and `mcp-tokens/`; and the built-in
`session_search` read all of `state.db` in the runtime's own process, so
narrowing the commands alone could not have closed it.

**Decision.**

1. **A home per Code mode run**, `<data>/hermes-code-<run id>` (the id is
   one the app makes, `run_` and hexadecimal digits, checked before it
   names a path: `code_runtime::home_path`). Its `config.yaml` is rendered
   for it alone (`code_runtime::render_config`: its own completion proxy
   and token, the code tools, the checks and the notes' read tools; no
   server of the app's chat), its `state.db` holds its conversation and
   nothing else, its caches, skills and soul are its own.
2. **Its jail opens that home alone** (`JailKind::CodeRuntime`): its home,
   its installation, the projects' references; never the sandboxed home,
   the shared home, another run's home, `hermes-mcp/` (the shared proxy's
   coordinates and token) or the gallery. The data folder's refusal does
   the rest.
3. **The conversation moves through the app**, never through a shared
   folder: when its runtime first starts, the app takes the conversation
   out of the sandboxed home and into the run's home; when Code mode stops
   (or its run changes), back. Each move is the runtime's own export and
   import (`subrosa_admin.py`, ops `export_session`, with the compression
   lineage, and `replace_session`), each run in a jail: under the
   sandboxed home's reader for that home, under a reader of the run's home
   (`sandbox_profile::prepare_code_reader`) for the other. The export the
   jail wrote is data: an import may name only that conversation, its
   lineage in the home it lands in, or sessions that home does not have;
   never another conversation of that home, which it would replace. The
   app's own durable rows do not hold a Hermes conversation unless an
   account mirrors it, so they cannot be the source; the runtime's own
   format is.
4. **Read where it lives.** While Code mode runs, the webview's reads and
   writes of that conversation go to its run's runtime, or, when that is
   not running, to a one-off reader of its home (`home_split::api_json`,
   `code_runtime::route_for`). The list of conversations still shows the
   sandboxed home's row for it (its title and preview as Code mode found
   them) until it is given back.
5. **Kept or removed, by a written rule.** A run's home lives while its run
   is Code mode's (an app restart takes it up again); when Code mode
   stops, the conversation is given back and the home removed; a home that
   could not give its conversation back is kept and said in the log, and
   `sweep_homes` tries again at the next start of a Code mode runtime. A
   home whose run is no longer running and was never given a conversation
   is removed. Past six kept homes, the caches of the oldest no runtime
   uses are emptied (they are rebuilt; the conversation stays).
6. **Every build's data folder is closed**, not only this build's
   (`sandbox_profile::every_builds_data`, audit D1):
   `~/Library/Application Support/xyz.carpediem.subrosa*` and all they
   hold, the CLI's `--data-dir` folder, then this build's closed list. The
   runtime's installation is read wherever it lies (in the app it is this
   build's own; a test or a CLI run may use another build's), with the
   metadata of the folders on its way, nothing else of that build. Its
   path is written canonical in every profile (the CLI's too): Seatbelt
   judges the real path, and a runtime reached by a link into another
   build's folder fell under the closing rule; the link itself stays
   readable, since the command is started by its path (measured, the
   gate's two real CLI runtimes did not start before it: `execvp` of the
   linked `hermes` refused).
7. **The notes' server is narrower than the jail that drives it** (audit
   D7): the person's home refused but for the database and its side files,
   the secret conversations' list beside it (`search_past_chats` works for
   the shared runtime again, D5), the scripts, the runtime and the
   interpreter's own installation; the interpreter the one program it may
   run; the measured system services; no signal to another process; the
   provider proxy's port (none for a read-only server) and the system log.
8. **A kernel limit, written (audit D9):** inside a refused folder, `stat`
   answers `EPERM` for a file that exists and `ENOENT` for one that does
   not; the existence of a name can be told, never its size, its
   attributes, its content or the folder's listing. Seatbelt has no rule
   that hides it.

**What it does not do.** The commands of a Code mode runtime still read its
own home, its own conversation included, and its own tokens (its
completion proxy's, its relay token): what they can reach with them is its
model and the notes' read tools. Measured while testing the notes'
server's profile: `(deny signal (target others))` refuses a `SIGTERM`, but
a `SIGCONT` sent from under it was not refused; the test holds the
`SIGTERM`. Whether the kernel mediates `SIGCONT` at all is not settled
here, and the same rule guards the jail.

## Addendum 2026-11-16: a conversation comes back only as it was given, signals and runtimes closed (lot C4.1b, third pass)

The counter-audit of the second pass (6.8/10) found the give back trusting
the jail (H1): the run's `state.db` is the jail's to write, so its export
is a request, and the import kept a `parent_session_id` the run had made
up. Measured: a run made its conversation a child of the person's chat A
and added a message; given back, resuming chat A loaded the injected
message. It also found the waiting room of the notes' relay shared between
runtimes (M2), a runtime that its own commands could keep out of the relay
(B1), homes of runs left `running` never swept (B2), a runtime folder
opened wherever it led (B3), and the second pass's note on signals wrong
(B4).

**Decision.**

1. **The app records what it gives, outside every jail** (H1,
   `code_handoff.rs`): at take in, `code-handoff/<run id>.json` in the
   app's data folder (no profile opens it) holds the exact ids given, the
   parent each had, and the conversation's revision in the sandboxed home.
   At give back the export is admitted only when every id is a given one
   (with the parent it was given) or a NEW id whose parent chain, through
   new ids of the same export, ends on a given one (a compression made in
   the run); a message must belong to the session that carries it; only
   the fields the runtime's import reads pass (`SESSION_FIELDS`,
   `MESSAGE_FIELDS`). Anything else refuses the whole import, with a
   sentence in the log: the conversation stays in the sandboxed home as it
   was at take in, and the run's export is archived in
   `code-handoff/archive/`. The admin script replaces the ids the app names
   (`given`), never a lineage read in a database a jail writes, puts them
   back if the import fails, and still refuses an export naming another
   conversation of the home.
2. **A conversation that moved outside Code mode is never written over**
   (M4): the sandboxed home's copy is read again at give back; when its
   revision (its sessions' messages, hashed) differs from the one recorded
   at take in, or it is gone, the app's version stays and the run's is
   archived.
3. **A stop and a start never run beside each other** (M4): the stop takes
   the start lock for its whole length (`stop_under_lock`), `connect` reads
   the stopping mark and the record again once it holds it, and a runtime
   whose chat started stopping, or whose record moved on, while it
   started is stopped at once rather than registered (`register`). Every
   move of a conversation (take in, give back, sweep) happens under that
   lock.
4. **Every home left behind is handed back** (B2): the sweep, at each start
   and now at launch and resume (`background::sweep`), gives back the
   conversation of any home no runtime uses (a running run's included: the
   app was killed, or its runtime died; its next start takes it in again)
   and removes the home; a home whose give back could not run is kept.
5. **A runtime folder is opened only when it is one** (B3,
   `runtime_dir_admissible`): its canonical path is named `hermes-runtime`
   and lies outside every `xyz.carpediem.subrosa*` data folder, or is
   exactly a build's own `hermes-runtime`. Otherwise no profile is written
   and nothing starts (the app's jails, the notes' server, the CLI).
6. **Signals** (B4): every jail and the notes' server now say
   `(deny signal)` then `(allow signal (target same-sandbox))`.
   **Correction of the second pass's note:** the audit measured that
   `(deny signal (target others))` lets every signal through, `SIGTERM` and
   `SIGKILL` included, to a process of the sender's own process group,
   whatever its sandbox; the `SIGCONT` seen "not refused" came from that,
   not from the kernel. The rule held only because each jailed launch has a
   session of its own. The new form does not depend on it, and its test
   sends `TERM`, `KILL`, `STOP` and `CONT` from inside each jail to a
   process of the same group outside it: all refused; its own child it
   still stops.

**The relay** (the notes' server, ADR-0127 addendum of the same day, M2 and
B1): each Code mode runtime has a listener of its own, closed with it, and
its jail reaches that port alone; a token's first connection (the
runtime's own, made by its MCP discovery at launch, before any turn and so
before any command) keeps its place for as long as it lives, and anything
else with the same token holds two places at most.

**What it does not do.** A command still holds its runtime's relay token
(the runtime reads it from its config, so its commands can): with it, it
reaches the read tools and two places, never the runtime's. If the
runtime's own connection ends (`/reload-mcp`), a command connected at that
moment may take its place until it lets go; that harms only its own run. A jail is not bounded in the files it opens: a flood of connections that
it keeps open can take every ephemeral port of the machine (measured while
testing: then no loopback connection of anything opens); Seatbelt has no
rule for it, and the app does not lower the jail's file limit. That is a
denial of service of the machine, not a read or a write.

**Measured (2026-11-16, offline, free).** The audit's own essay, through the
app's take in and give back, under the run's real jail: the agent makes its
conversation a child of chat A and adds an injected message; the give back
refuses the whole import, chat A resumes as itself with its two messages,
and the conversation stays as given; a run that only adds a turn is taken
back. The counter-audit's essays of both passes, replayed on a copy as
tests of non-regression: every `defect_*` of the first pass and the
second's `defect_sigcont_leaves_the_code_jail` now fail (their defects are
gone), every `holds_*` passes, and the first pass's `lab_server_profile_reach`
still fails as in the second (the notes' server runs no `/bin/sh`);
`lab_cross_eviction_in_the_waiting_room`,
given each runtime its own relay as the app now does, serves 100 greetings
of 100; its shell essays: the import guard holds, and `lineage_hijack.sh`
stops at its first import, which no longer runs without the app's `given`
(chat A unchanged). Two of its essays describe what this pass leaves: a
command that connects before its runtime takes the runtime's place
(`defect_a_command_can_exhaust_the_relay`, the order a runtime's launch
prevents), and `lab_secret_mark_and_the_runs_home`, which calls the marks
without the take in that now carries them. The pinned runtime under its
Code mode profile, unchanged: ready in 1.2 s, 131 MiB at start, 231 MiB
after the turn, its ledger holding the refused `example.org` alone.

**The third campaign** (on a copy, the reaper's barrier checked by `cmp`
before and after each mutant): 12 mutants, 12 killed, one per point and
the audit's two survivors: the give back's parent check removed (H1), the
admin script's guard off (the audit's P3), the closed list of fields not
applied (M1), one waiting room for every relay (M2), the secret mark not
carried (M3), the stop looking for its runtime before it takes the lock,
a runtime registered whatever the stop, the revision ignored (M4), no cap
on what shares a token (B1, the audit's P4), homes left behind kept (B2),
any runtime folder opened (B3), the second pass's signal rule (B4). M2
survived twice first: the test's flood held its connections and stopped at
its file limit, then its greetings came too fast to wait; it now churns
(each connection reset when dropped) and a greeting takes 60 ms, as a
runtime's relay script starting under load may.

## Addendum 2026-11-16: a jail's open files bounded (lot C4.1b, fourth pass)

The third pass wrote as a limit that a jail could take every ephemeral port
of the machine by keeping connections open; the counter-audit asked it
closed (B4).

**Decision.** Every process started in a session of its own
(`sandbox_profile::own_session`: the runtimes, shared and of Code mode, the
CLI's, the notes' server, the readers, a jailed run) has `RLIMIT_NOFILE`
bounded, soft and hard, to `JAIL_OPEN_FILES` (1024) before it runs: four
times the 256 macOS gives an app it starts, which the runtime already lives
in; the real runtimes of the tests run under it. A process cannot raise a
hard limit; tested from inside a Code mode jail (`ulimit -Hn 4096` and
`ulimit -n 2048` refused). What remains: the bound is per process, so a
jail that starts many processes holds more ports, each bounded; that is a
denial of service of the machine, ended with its Code mode, and still not a
read or a write.

**The counter-audit's mutants** P3 (the admin script's guard off) and Q4
(the run not read again under the start lock) are now killed by the suite
itself (`the_admin_script_never_replaces_another_conversation`, skipped
where no runtime is installed; `a_start_is_refused_when_its_run_changed_while_it_waited`).

**The fourth campaign** (on a copy, the barrier checked by `cmp` before and
after each mutant): 6 mutants, 6 killed: the run's proxy reading the
session a request names (M-1), the counter-audit's Q3 in this pass's form
(the home read in the request), Q4, P3, a content part of another type
relayed (B1), the open files unbounded (B4). The counter-audit's third
essays replayed: every `holds_*` holds; its M1 essay now has the video,
the unknown part, audio by address and a provider's `tool_choice` refused;
its M3 essay still prints a made-up session not held, because it asks the
general rule directly, which a run's proxy no longer uses (the run's proxy
itself, tested, refuses it); its B1 essay shows the `/reload-mcp` limit,
left for later with the oversized export (`_pilot/suivis.md`).

## Addendum 2026-12-03: kept tool outputs are copied out; the admin answer is bounded (L307, L73)

**A run's kept tool outputs (L307).** A jailed run of the CLI keeps a long tool
result in `<run's temp folder>/hermes-results/<call id>.txt`, and the folder is
removed at the end of the run. Before it goes, `code::guard::output_keep` copies
the files to `<data>/code-cli/outputs/<run folder's name>/` (private) and the CLI
says where on its error stream. Of the two options (copy, or tell the person the
file goes), copying was chosen because the person loses nothing, and it is as
safe as the alternative because of how it reads: only the run's own folder, by
listing it, never a path the runtime reported (the agent writes there, and an
event's path is text it could shape); every folder on the way and every file
opened without following a link (`confined::Root`); regular files only, with a
name the runtime gives (`[A-Za-z0-9_.-]`, `.txt`); each file at most 16 MiB, 200
files and 128 MiB a run; a copy never replaces a file; the last 20 runs' copies
kept. What is left out is said, never cut. The event's `path` still names the
run's folder, which is gone: it is the agent's path during the run, and the
copy's folder is what the person is told.

**The admin answer is bounded (L73).** The answer of an admin call (a run's
whole conversation for `export_session`) was read whole into memory. It is now
read within 64 MiB (the runtime's import takes 5 MiB a session and an export
holds 64 at most): past it the call fails with a clear, translated sentence, and
a give back that meets it keeps the run's home as every other failure does.
A conversation that large is never taken back by retrying, so the home stays
and its retry at each start stays too: left for later, with the cost of a
conversation never returning being a person's to read, not lost.

## Addendum 2026-12-03 (read again): what the second look of the merge closed

- **A folder full of entries must not fill the app.** `output_keep` said every
  entry it left out, one sentence each, so a `hermes-results` folder the agent
  had filled with a million names would have been a million sentences in memory.
  Twenty are said, the others counted in one (`N more entries were left out.`).
  The size of a file is asked of its entry (not followed) before it is read: a
  sparse file of a terabyte is said too large without a byte read. Under
  Windows the names it keeps for devices (`CON`, `NUL`, `COM1`...) are never an
  output name, with any extension. The copy runs only for a jailed run, so
  none of this is reachable off macOS and Linux today; it is closed so the day
  it is, it holds.
- **The data folder git is given is plain.** `checked_data_dir` returned the
  `canonicalize` form, which under Windows is verbatim (`\\?\C:\...`), and the
  timeline's stores and the views of `repo_git::View` are named to git as its
  `GIT_DIR` under it. Git for Windows answers "not a git repository" to a
  verbatim `GIT_DIR` (it does not read a verbatim `GIT_CONFIG_GLOBAL` either,
  L362; a verbatim `GIT_WORK_TREE` or `GIT_CEILING_DIRECTORIES` is taken):
  measured on the PC, `_pilot/merge/mpr2/wprobe.log` and `wprobe2.log`. It is
  now written plainly
  (`repo_git::plain_path`, which keeps the verbatim form where the path is too
  long or holds a name only it can spell). Unchanged off Windows.
- **Three mutants the first pass left alive are tested.** The call of `keep` in
  a runtime's `shutdown`, the bound `run_blocking_in` reads an answer with, and
  the call of `names_unknown` in `file_is_secret` each have a test now: a
  runtime over a stand-in child, a fake interpreter that writes a sparse answer
  one byte past the bound, and a test seam naming a file no handle can be opened
  on (the only system that makes one is Windows).

## Addendum 2026-11-06: the shared home's plugin, rewritten whichever home starts

The first start under this ADR sets aside what a jailed process could have
planted in the shared home, but spares the app's own plugin folder
(`plugins/subrosa_guard`), which only the starting home's runtime rewrote.
When the sandboxed home starts first, a file planted there before this ADR
(a module beside the plugin, a `__pycache__` whose bytecode compiled
unchecked is loaded without its source) stayed for the gateway to load
outside the jail. `home_prep::prepare` now makes the shared home's plugin
folder exactly the app's two files right after the set-aside, whichever
home starts, and so does every gateway start (`before_the_gateway`).
Found by the security audit of the merge with the code plan.

## Addendum 2026-11-07: a gateway already running

Rewriting the shared home's plugin folder does not unload what a running
gateway loaded before. When a start finds there what was not the app's
(removed, `__pycache__` included, or one of the app's files holding
something else), it says so in the log and asks the shared home's gateway
to restart once (`quarantine::ask_gateway_restart`), which the next runtime
start does, on the shared home whichever home starts. A clean folder asks
nothing. Found by the re-audit of the merge with the code plan.
