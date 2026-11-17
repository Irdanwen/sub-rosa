# ADR-0127: A run reaches the network only through its own proxy

Date: 2026-11-15. Status: accepted. Lot C4.1 of the Code plan (palier P4,
"egress, then external engines"). Builds on
[ADR-0140](0140-the-jail-writes-nothing-read-outside-it.md) (the jail, its
loopback ports, its marks), [ADR-0123](0123-code-events-are-one-neutral-contract-with-two-adapters.md)
(the code CLI and its runtime), [ADR-0126](0126-code-rules-judge-each-command-and-ask-what-they-cannot-read.md)
(the rules ask before a network command; secrets) and
[ADR-0128](0128-an-external-engine-reaches-carpe-diem-through-a-metered-passthrough.md)
(the passthrough, whose loopback port a run keeps). The credential masking
follows the design of `anthropics/sandbox-runtime` (Apache-2.0), read on
2026-10-23 and reimplemented: no line of it is taken. No migration (the
ledger of migration 021 carries the rows).

## Context

`egress.rs` makes "every host this binary can reach is declared" a tested
promise, but only for the requests the app's own Rust sends. Under the jail
(ADR-0140) a run's commands wrote only where they were allowed, and
connected anywhere: the profile closed the loopback to the app's own ports
and refused UDP and IPv6, and left every outbound IPv4 connection open. A
`curl`, a `git push`, a package installer or a prompt-injected script could
send the project anywhere, and nothing recorded it. The plan's P4 gate asks
for the opposite: no host absent from the declared list in the egress ledger
during a bench pass with each engine.

## Decision

1. **One proxy per run, on the loopback** (`src-tauri/src/code/egress_proxy/`).
   `RunProxy::open` binds `127.0.0.1` on a free port, with a token of its own
   (24 random bytes), and serves on a thread and a runtime of its own, 64
   connections at most. A client authenticates with `Proxy-Authorization:
   Basic` (any user, the token as password, compared in constant time; two
   such headers refuse). The runtime is given `HTTP_PROXY`, `HTTPS_PROXY`,
   `ALL_PROXY` (both cases) as `http://run:<token>@127.0.0.1:<port>`,
   `NO_PROXY=127.0.0.1,localhost,::1` and `NODE_USE_ENV_PROXY=1`, after the
   isolation that removes the person's own proxy variables. Dropping the
   proxy closes the run: its port answers no more.
2. **The run's list, the refusal first.** The list is the declared hosts
   that serve the run (rows of `DECLARED_EGRESS`, checked to be there as
   written, or the run does not open) and the exact names the person allows
   for this run (`--allow-host` on the CLI, "Allow for this run" on the
   card). A name is compared after normalization (case folded, one final dot
   dropped, an international name in punycode, a number in any of its URL
   forms read as an address: `127.1`, `0x7f.0.0.1`, `2130706433`). A wildcard
   is read only from the declared list and means exactly one more label
   (`*.example.com` is `a.example.com`, never `example.com` nor
   `a.b.example.com`), never over a one-label parent. Refused before any list
   is read, whatever the person added: a port other than 443 for a tunnel
   and 80 for a plain request; `localhost`, `metadata`, `instance-data`,
   `wpad` and the suffixes `.localhost`, `.local`, `.internal`, `.home.arpa`,
   `.arpa`, `.lan`, `.test`, `.invalid`, `.example`, `.onion`; any one-label
   name (the system's search domains would complete it); any address written
   as one that the declared list does not name; and every address outside
   public unicast (a positive rule: IPv4 outside every special-purpose block,
   the shared space `100.64/10` included, IPv6 only in `2000::/3`; a mapped,
   compatible, NAT64 or 6to4 address judged by the IPv4 it carries and
   refused even when that one is public, Teredo refused).
3. **The proxy resolves, and judges what it resolved.** A name on the list is
   resolved once by the proxy; every address it resolved to must pass the
   address rule, or the name is refused whole; the connection goes to one of
   those very addresses. A second answer of the resolver (DNS rebinding)
   reaches nothing. Public by its range is not enough: an address of one
   of this machine's interfaces, or one inside the prefix of an interface's
   link (a home or office network that hands out global IPv6, or a public
   IPv4 on the interface), is refused too. The interfaces are read again
   (`getifaddrs`) at every judgment, since the network changes; when they
   cannot be read, everything is refused (added after the security review
   of the same date).
4. **A tunnel greets the host it was opened for, as defense in depth
   only.** After `CONNECT`, the proxy reads the client's first TLS record
   before contacting anything: a ClientHello whose single `server_name`
   equals the target, or the tunnel is refused (no readable name, two names,
   another name, not TLS). This stops a client that names one host to the
   proxy and another to the server in clear. **It does not stop domain
   fronting behind a shared front**: a CDN serving many customers routes on
   the `Host` header inside the encrypted connection, so a tunnel opened and
   greeted for `a.cdn.example` can still ask for `b.cdn.example`, and
   nothing short of decrypting the connection (refused, point 6) can see it.
   **The list filters connections by name and by address; it does not
   guarantee the final site behind a shared front.** The card and the CLI's
   documentation say so. For the same reason the declared list holds no
   wildcard but those in a closed, exact list (`policy::PERMITTED_WILDCARDS`,
   empty today), and a run whose declared entries hold another does not
   open; a test checks every row of `DECLARED_EGRESS`.
5. **The kernel enforces it.** The run's Seatbelt profile ends, after every
   other rule, on `(deny network-outbound (remote ip "*:*"))` and the refusal
   of the system resolver's socket (`/private/var/run/mDNSResponder`, so no
   byte leaves in a name asked for; `localhost` still resolves from the hosts
   file), then allows again the run's loopback ports alone: its proxy, the
   passthrough when its engine uses it, and the app's ports the runtime
   already had (provider proxy, dashboard, code service). The refusal comes
   after the authorizations, the loopback grant after it: measured on macOS
   26, a refusal that tries to spare the loopback (`require-not`) refuses it
   too, and the last matching rule wins. `profile::ends_on_the_runs_network`
   is the order test. A program that ignores the proxy variables is refused
   by the kernel (`EPERM`), measured for curl with `--noproxy` and for a
   Python socket, to public, private, IPv6 and mapped addresses.
6. **Credentials, as far as is honest without a man in the middle.** npm's
   and GitHub's variables (`NPM_TOKEN`, `NODE_AUTH_TOKEN`, `GH_TOKEN`,
   `GITHUB_TOKEN`) and those the person declares (`--mask-env`) reach the
   runtime as a stand-in, `subrosa-masked-<name>-<hex>`, made for the run:
   the real value never enters the jail. The proxy reads every byte of a
   plain request (port 80): a stand-in there, in a header, in a `Basic`
   value or in the body, is refused and the connection cut, with a ledger
   row saying whether the host was approved for that credential. **The proxy
   never puts the real value back.** sandbox-runtime substitutes it toward
   the approved hosts; in a tunnel the proxy sees only the TLS greeting, and
   writing a header inside it means decrypting the connection with a
   certificate of the app's own installed in the run's trust stores. That
   is a man in the middle of every connection of the run, a private key the
   app would have to hold, and a trust store each tool reads differently; it
   is not done. In clear text the substitution would be possible and would
   send the real credential readable by anyone on the way; it is not done
   either. So a command that needs the real credential (a private package, a
   push) cannot have it from the jail, which says so by failing to
   authenticate; the person's own tools, outside it, can.
7. **One ledger row per connection** (migration 021, no new column): the host
   as normalized, the method (`CONNECT` or the request's), the bytes each way,
   status 200 when opened, 403 refused, 407 without the run's token, 502
   unreachable, the duration, and the purpose `code egress <run id> port
   <port>: <allowed|refused>, <reason>`. Never a byte of content. The
   passthrough's rows keep their own purpose (`code run <id>`), which its
   gate counts. The code CLI, which has no app, writes the rows to the app's
   database every 4 s and at the run's end.
8. **Where it applies.** The proxy is opened, and the profile closed, where
   a jail is one run: the code CLI's runtime (the bench), and the folder's
   commands that runtime runs (`jailed_run` inherits its profile and
   environment); an external engine (C4.3, C4.4) opens one the same way. A
   jailed CLI run whose proxy cannot open does not start; a headless runtime
   started jailed without one is refused outside tests. **The app's own
   sandboxed runtime is not covered:** it is one process for every chat,
   Code mode or not, and its profile is fixed at its spawn, so it cannot
   carry one run's list. The card says so ("Network not filtered") rather
   than show a filter that is not there. Without a jail (Windows, the
   unrestricted mode) there is no proxy to impose, and the card says
   "Without sandbox".
9. **The card** (`RunNetwork.tsx`, in the run bar after the budget): what the
   run may open, the hosts it opened with their connections, its twenty most
   recent refusals in words, and "Allow for this run", offered on a refusal
   for not being on the list and as a field. It adds to that run's list
   only, in that process; a wildcard, an address or a reserved name is
   refused with a sentence.

## What the gate measured (2026-11-15)

An offline pass of the bench's engine (`tests/code_egress_cli.rs`: the code
CLI, its real pinned runtime under its real jail and proxy, a played model,
two tasks) found what the runtime sends by itself, which nothing recorded
before: **`openrouter.ai`** (its model metadata, `agent/model_metadata.py`)
and **`pypi.org`** (its update check, `hermes_cli/banner.py`), each at every
start. Both are now refused and recorded; neither is declared. Over the two
played tasks the ledger held 6 rows, all refused: `openrouter.ai` 3,
`pypi.org` 2, `github.com` 1 (the scanner download below). The P4 gate
("no undeclared host in the ledger") is therefore **not met for Hermes yet**:
0 undeclared host opened, 2 undeclared hosts tried. Turning them off needs a
setting of the runtime or a managed patch, which this lot does not add; the
end-to-end test holds the list to exactly these two, so a third fails it.
With `--allow-host github.com`, a scenario's commands reached github.com
through the proxy, were refused `exfil.example.org`, and were stopped by the
kernel going around it. The runtime also tries, in every session, to
download its command scanner (`tirith`, `tools/tirith_security.py`) from
GitHub's releases: `github.com` (declared, refused when the run does not
list it) and, once github.com is allowed, its redirect to
`release-assets.githubusercontent.com` (undeclared, refused). Its checksum
comes from the same release it downloads, not from a fingerprint the app
holds.

## Alternatives rejected

- **A proxy for the app's shared runtime.** One list for every chat, or a
  chat's network closed by a Code mode run in another: neither is "this run
  only". A Code mode runtime of its own is the way, a later lot.
- **TLS interception to substitute credentials.** Point 6.
- **Judging the name only.** A listed name that resolves to `127.0.0.1`,
  `10.0.0.5` or `169.254.169.254` would reach the machine, the network or
  the cloud metadata; judged after resolution, it does not.
- **A SOCKS proxy.** Clients would resolve names themselves before asking,
  and the resolver is closed to them; `CONNECT` carries the name.
- **Opening every port of a listed host.** A tunnel to 443 is TLS the proxy
  can check; anything else would be bytes it cannot read.
- **A new ledger table.** The P4 plan has no migration; the purpose column
  carries the run, the port, the decision and the reason.

## Consequences

- Under the CLI a run's network is its list, nothing else; a bench task that
  needs a registry needs `--allow-host` for it, and the rules (ADR-0126)
  still ask before a network command.
- DNS inside a run's jail answers only `localhost`: a tool that resolves a
  public name itself before connecting fails at once instead of at connect.
- Residual: domain fronting behind a shared front an allowed host sits on
  (point 4); the app's shared runtime (point 8); the runtime's own two
  undeclared hosts (the gate); bytes inside an allowed tunnel are the
  host's to judge (an allowed host that accepts uploads is a way out, which
  is why the default list of a Hermes run is empty).

## Addendum 2026-11-15: the ledger is complete by construction, the environment is closed

An independent audit (7.1/10) found the kernel and the proxy sound, and the
ledger and the masking not. Its essays are kept as tests
(`egress_proxy/audit_tests.rs`), each defect turned into what must hold.

**The ledger (D1, D2, D3, D4, D10).** The ledger is the P4 gate's measure,
so it may not lose a row, and nothing may open without one.
- A connection opens only once its decision row (host, port, run, decision,
  reason) is **stored**: the proxy hands the row to its writer and waits for
  the answer before it contacts the host (`RunState::record`, a bounded
  queue of 1,024 rows, so a flood waits for its turn rather than pushing
  anything out). A second row at the end adds the bytes and the duration
  (`closed, ended`). Every refusal has its row before its answer, the 503
  past 64 connections included. Ten thousand empty connections are ten
  thousand rows (test).
- The ledger is a `LedgerSink` the run is opened with; without one, the
  run's proxy does not open. The code CLI's is the app's database
  (`PoolLedger`, one transaction per batch); a database that cannot be
  opened and the run does not start. A write that fails breaks the run's
  ledger: from then on every connection is refused (`egress ledger
  unavailable`, said on the card), the rows not written are counted
  (`lost`), and at the run's end a row says how many were lost and the run
  fails. No shared buffer, no eviction, no silent loss.
- The end of a run closes every connection still open, waits up to five
  seconds for their last row (`closed, ended by the run's end`), then stops
  the listener; a connection that could not write in time is cut and
  counted lost. The CLI closes the proxy after the runtime is stopped.
- A malformed host is written `-`, never the client's bytes.

**The environment (D7, D8).** A jailed run's environment is a closed list,
by construction (`headless::close_the_environment_from`, built on
`child_env::closed` shared with lot C5.1): who the person is, their locale
(`LANG`, `LC_*` without a `/`), terminal and temp folder, `SHELL` (the one
thing of theirs the runtime needs, named), and what the app sets itself
(its home, the toolchain's `PATH`, the run's proxy). Nothing else enters,
whatever its name: `HOMEBREW_GITHUB_API_TOKEN`, `GH_ENTERPRISE_TOKEN`,
`npm_config__authToken` and anything nobody planned are absent (test). The
person may declare a variable for the run (`--pass-env`, passed as it is,
never a value that holds a provider key) or declare it secret
(`--mask-env`, passed as a stand-in). Nothing is masked by default any
more: the defaults are absent, which is stronger. The folder's commands
the runtime runs (`jailed_run`) start from the same closed list. A
stand-in is found as written, in capitals, percent-encoded, and in base64
at every alignment in both alphabets.

**The card (D9, D11, D12).** Its state comes from the session's runtime as
the app recorded it (`session_owner`), never from what the machine could
do: the sandboxed runtime on a machine that jails is "Network not
filtered"; the unrestricted runtime, or a session whose runtime is not
known, is "Without sandbox: nothing limits what the assistant writes or
where it connects". "Allow for this run" carries the run the card shows,
and is refused once that run is no longer the chat's. The card takes its
keyboard and focus from `useModalFocus`; its counts have their singular.
The app's shared runtime stays out of this lot: the card says so, and a
runtime of its own for Code mode is a later lot.

**The proxy (D5, D6, D13).** A request head is read strictly: every line
ends in CRLF, no other control byte, no folded line, header names are
tokens; anything else is refused before it is judged. A ClientHello with
`encrypted_client_hello` (or its outer extensions) is refused: the name
the server acts on is hidden. The address rule refuses the special blocks
inside `2000::/3`: `2001::/23` whole, `2001:db8::/32`, `3fff::/20`,
`5f00::/16`.

**The runtime's own three hosts, without a patch.** The gate's finding
(`openrouter.ai`, `pypi.org`, `github.com`) is closed by what the app
writes, not by changing the runtime:
- `pypi.org`: before each start the app writes the runtime's own update
  check cache, `$HERMES_HOME/.update_check`, dated now, with the pinned
  version read from its source: the runtime reads it instead of asking,
  for six hours, longer than a run. The jail cannot write that file;
- `openrouter.ai`: the run's config holds `model.context_length`, the
  model's window from the operator's catalog (read through the run's
  backend, and announced in the provider proxy's `/v1/models` too), else
  the runtime's own minimum, 64,000 tokens, which only makes it compress
  sooner. With a window in its config the runtime never looks one up;
- the command scanner (`tirith`): the pinned runtime ships no binary, so
  it would download one from GitHub's releases at every session, its
  checksum from the same release. `TIRITH_ENABLED=0` is set for the run:
  the code rules (ADR-0126) already judge every command before it runs,
  and a download the app does not pin is what this lot keeps out.

Measured on 2026-11-15, offline and free (`tests/code_egress_cli.rs`, the
code CLI with its pinned runtime under its real jail and proxy, a played
model): three tasks, two with a model whose window the catalog does not say
(config `context_length: 64000`) and one with a window announced
(`131072`, in the config and the provider proxy's listing): **0 ledger
rows, 0 undeclared host, opened or tried**. The runtime contacted nothing.
The scenario run with `--allow-host github.com`: github.com opened (its two
rows), `exfil.example.org` refused, nothing else; no `pypi.org`,
`openrouter.ai` nor release download. The bench test holds the list of
undeclared hosts to none, and a lost row fails it. The P4 gate is met for
the Hermes engine on this measure; a paid pass on the real bench remains to
be run with a real model id, at a cost written beforehand.

## Addendum 2026-11-15: a busy ledger is waited for, a secret's name is never passed as it is

The counter-verification (9.5/10) left two low defects; both are closed
at the merge into the plan.

**A reader held a few seconds no longer fails the run.** The ledger's
database was in `delete` mode: a read transaction held past the pool's
5 s busy timeout (the app, a backup, the person inspecting the database)
made the row count lost and closed the run's network for good. Now a
batch whose write fails because the database is busy (`database is
locked`) is written again, whole (a failed batch is rolled back), with a
growing delay, for 20 s at most (`LEDGER_RETRY_FOR`); past that, and at
once for any other failure, the rows are lost and the run fails, closed,
as before. Tested on a real SQLite file with a reader held 6 s
(`ledger_retry_tests`).

The CLI does not change the database's journal mode (the pilot's
decision, the same day). WAL would be a property of the file, so of the
whole app's `notes.sqlite3`: its `june_context` MCP reads it read only,
under the jail at times, and a read-only reader of a WAL file must write
its `-shm` or fail; the account's synchronisation and backups read the
file too. The bounded retry closes the defect on its own. A test holds
it: after the CLI's opening of the database and rows written, the file
is in the mode it had, and no source of the proxy or of the CLI sets one.

**`--pass-env` refuses a secret's name.** It gave the run a variable's
value as it is, whatever its name. A name a secret wears is now refused,
by the secret files' own list of words (lot C3.5,
`secret_formats::sensitive_key`: `token`, `key`, `secret`, `password`,
`auth`, `credential` and their roots), and the refusal says to use
`--mask-env`, which gives the run a stand-in swapped for the value only
toward the hosts it may reach.


## Addendum 2026-11-15: a chat in Code mode runs in a runtime of its own (lot C4.1b)

Point 8 left the app's shared runtime out: one process for every chat, its
profile fixed at its spawn, so a chat in Code mode ran unfiltered and its
card said "Network not filtered". It is now given a runtime of its own.

**Decision.**

1. **A runtime per chat in Code mode** (`hermes_bridge/code_runtime.rs`,
   command `code_runtime_connect`). The webview asks for it before every
   RPC of a stored conversation (`useHermesGateways.gatewayForSession`,
   `resolveRuntimeSession`); the app answers with the chat's own runtime
   when the chat is in Code mode on a run of the step timeline, its
   conversation is the sandboxed home's, and the jail engages; otherwise
   with nothing, and the chat keeps the shared runtime. The conversation is
   the same row of the same `state.db`: the runtime of its own shares the
   sandboxed home and resumes it there (`session.resume`), the shared one
   picks it up again when Code mode stops. A chat without Code mode is
   never routed to it; an unrestricted chat never is.
2. **How it is launched**: `jail_reaper::spawn_in_run` with a mark of its
   own, `sandbox-exec -f hermes-sandbox-code-<hash>.sb` (the sandboxed
   runtime's profile over the same home through
   `sandbox_profile::app_jail_profile`, the run's folder granted, a temp
   folder of its own `sr-jc<hash>`, the app's data folder closed (ADR-0140
   addendum of the same date), then `egress_proxy::profile::network_section`
   last: every connection refused but its loopback ports, the resolver
   closed); its run's `RunProxy` (ledger: the app's database, `PoolLedger`;
   the run's list empty, "Allow for this run" adds to it); the environment
   a closed list (`headless::close_the_environment_from`, the CLI's), the
   run's proxy variables after it. The run's next step is claimed by this
   runtime's plugin (`service::forget_run_spawn` before the spawn).
3. **Stopped by the reaper** (`kill_process_group`: its group, what
   descends from it, shares its session or carries its mark), then its
   proxy closed (its last rows written): when Code mode stops
   (`code::commands::stop_app_run`), when the chat's run or folder changes,
   when it is found dead at the next message, and when the app quits
   (`RunEvent::Exit`). A crash of the app leaves it to the reaper's sweep of
   the jail's orphans at the next start, as any jailed runtime.
4. **Its three hosts, without a patch, for a home it shares.**
   `TIRITH_ENABLED=0` (its environment); `.update_check` written before its
   start; the model windows: `model.context_length` cannot go in the shared
   `config.yaml` (it applies to every chat's model in the shared runtime),
   so the app writes the runtime's own two caches instead, both read before
   any probe: `context_length_cache.yaml` (`model@base_url`, every model of
   the operator's catalog and each of its reasoning-effort aliases, at its
   window, else 64,000) and `cache/openrouter_model_metadata.json` (the
   operator's models, dated now, rewritten at every message in Code mode;
   the runtime reads it instead of asking for an hour). Measured: with the
   first alone the runtime still asked `openrouter.ai` twice (the
   tool-search gate of `model_tools` looks the default model up with no
   endpoint, which skips the first cache, at every agent it builds, a
   delegated one included); with both, not at all. Both caches are shared
   by the shared runtime too, which therefore stops asking for that hour.
5. **One `config.yaml`, the strictest trust.** Both runtimes read the home's
   config again whenever it changes, and its shape depends on the folder's
   trust (ADR-0126, C3.2: the terminal's guarded `PATH`, no language
   server, no coding snapshot). `code::trust::runtime::home_trusted` shapes
   it as trusted only when every runtime of the home serves a trusted
   folder (`also_serving`, `no_longer_serving`): a Code mode chat on a
   folder not trusted holds the shared runtime back too, never the reverse.
6. **A bound.** At most two Code mode runtimes at once
   (`MAX_CODE_RUNTIMES`); a third chat's message is refused with a sentence
   ("Two chats in Code mode already run. Turn Code mode off in one of
   them..."), never sent through the shared runtime unfiltered. A refusal
   of the app is thrown to the send (`src/lib/code/runtime.ts`); only an
   answer without an error code (a shell without the command) falls back.
7. **The card** reads the run's proxy as before (`network_of`): a chat in
   Code mode on a machine that jails now shows "filtered", the hosts, the
   refusals and "Allow for this run".
8. **The webview** asks each Code mode runtime too whether a turn still
   runs (`session.active_list`); one that does not answer leaves its chat
   to its transcript (`unreachableSessions`), as an unreachable mode does.

**Measured (2026-11-15, offline, free).**
`code_runtime_tests::a_code_mode_runtime_contacts_no_undeclared_host`: the
pinned runtime under the Code mode profile, its run's proxy and ledger, its
closed environment, the app's own `config.yaml` (its model pointed at a
played one), the caches written by the app's functions, one turn of
terminal, background process, files, patch, search, todo, skills, session
search, delegation, a program that ignores the proxy (stopped by the
kernel, `EPERM`), and `cat`, `sqlite3` and Python `open()` of the notes'
database from the terminal (refused). **0 ledger rows: 0 undeclared host, opened or tried**; every tool step held. The P4 gate is met on this measure for a chat's Code mode runtime too.

**Cost of a runtime of its own**, measured on that run (an M-series Mac of
16 GiB): ready in about 1.2 s after its spawn (the dashboard answering);
its process group about 130 MiB resident at start, 210 to 230 MiB after a
turn with a delegation. Two at once cost about half a GiB more than the
shared runtime alone, which is why the bound is two.

**The targeted mutation campaign** (on a copy of the tree, the reaper's
barrier checked by `cmp` before and after each mutant; 10 of 10 killed):
the data folder's refusal removed (the kernel test reads the notes); the
closed list widened to the whole folder; the refusal written after the
runtime's state; the gallery given to every jail; the relay without its
token; the relay serving any server name; the notes' server reading all of
the app's data; a Code mode runtime's environment not closed; its scanner
switched back on; the home's config shaped on one runtime's trust.

**Residual.**
- The equivalent tested is the launch the app performs (its profile
  builder, its environment, its caches, its proxy) driven by a played
  model; a pass through the app's own window, and a paid one on the real
  bench, remain to be run.
- `start` itself (the AppHandle glue: config writes, `prepare_code`,
  registration) is exercised by no automated test; the pieces it calls
  are.
- A Code mode runtime lives as long as Code mode (or its run) does, not
  only while its run is followed: the idle let-go of the timeline does not
  stop it.
- The catalog cache is dated by its file: a Code mode runtime that builds
  an agent more than an hour after the chat's last message would ask
  `openrouter.ai` again, refused and recorded.
- The two runtimes share the home's `config.yaml`: a Code mode chat on a
  folder not trusted holds the shared runtime's language servers back for
  as long as it runs.

## Addendum 2026-11-16: an external engine is a run too (lot C4.3)

Claude Code (through its ACP adapter) is started as the CLI's runtime is:
under the CLI's profile with a home of its own
(`<data>/code-cli/claude-code`, closed but for its state folders), the
working folder granted, entered in its run with a mark of its own before
the spawn, in a session of its own; its network the run's proxy, the
profile's last rules allowing two loopback ports only, the proxy's and the
passthrough's; its environment the closed list. Its own traffic is turned
off by the variables its binary reads (names checked in Claude Code
2.1.323): `DISABLE_TELEMETRY`, `DISABLE_ERROR_REPORTING`,
`DISABLE_AUTOUPDATER`, `DISABLE_UPDATES`, `DISABLE_GROWTHBOOK`,
`CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`,
`CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY`, `CLAUDE_CODE_DISABLE_FEATURE_FLAGS`,
`CLAUDE_CODE_ENABLE_TELEMETRY=0`. Its shell's temp folder
(`CLAUDE_CODE_TMPDIR`) is the jail's own: by default it is
`/private/tmp/claude-<uid>`, which the jail refuses.

Measured on 2026-11-16, three bench tasks and four smoke runs with the real
engine and model: **0 row `code egress`**: the engine opened nothing and
tried nothing through the proxy; its only host was the operator's, through
the passthrough. The P4 gate (no undeclared host in the ledger) is met for
Claude Code on this measure. With a fake agent of the campaign, a `fetch`
through the proxy to an unlisted host was refused (`example.org`, 403, its
row written) and a direct connection to `1.1.1.1:443` was refused by the
kernel (`EPERM`).

## Addendum 2026-11-16: the engine's own traffic, and its end (C4.3, second pass)

The engine's environment adds the switches that keep the tools off its
closed list off (`CLAUDE_CODE_DISABLE_CRON` and nine others, ADR-0128's
fourth addendum). An engine that outlives its CLI is swept by a watch the
CLI leaves outside the jail, by the run's mark, the moment the CLI ends.
Over the second pass's real runs (five Sonnet bench tasks, the contract
run): 0 `code egress` row; the only host was the operator's, through the
passthrough.

## Addendum 2026-11-16: its own tokens, a routing that fails closed (lot C4.1b, second pass)

The independent audit (6.4/10) and an automated security review found the
Code mode runtime reaching the app's SHARED provider proxy, whose web
routes (search, a page read) contact any address outside the run's list
and outside its ledger, and whose token (in `hermes-mcp/`) opens the notes,
the calendar, health and finances; and the routing falling back to the
shared runtime, unfiltered, on any doubt.

**Decision.**

1. **A completion proxy per run** (`headless::start_provider_proxy_for_app`,
   the CLI's, with the app's conversation rules and project memory): its
   own port and token, `GET /v1/models` and `POST /v1/chat/completions`,
   every other route refused (404). The runtime's config names it, its jail
   opens its port and not the shared proxy's; the shared proxy's
   coordinates are outside its jail. The web tools (search, a page read)
   are not given to a Code mode runtime at all: a page the run needs is
   read through its run's proxy, with its list and its ledger (measured:
   `https://example.org` refused and recorded).
2. **The notes' tools are reads** for a Code mode runtime: a relay token of
   its own (revoked at its end) whose server runs `--scope=read-only`
   (notes, a note, dictations, project files, memories), never
   `create_note`, `append_to_note`, the calendar, health, finances or the
   other conversations (`search_past_chats`, removed from its list rather
   than made to see one conversation: its source is the app's history of
   every chat). The relay keeps room for each runtime (audit D6): a
   connection has 500 ms to greet, eight wait at most and the oldest is
   closed to make room, one token holds three servers at most.
3. **Routing fails closed** (`code_runtime::decide`, audit D4). A chat whose
   Code mode record is a run of the timeline goes to its own runtime or
   nowhere: its run not followed, its record unreadable, its home not
   told (no record and a shared database that cannot be read), its Code
   mode stopping or from before the runs: refused with a sentence. The
   webview throws every failure of `code_runtime_connect`, coded or not;
   only an answer "none" (no Code mode, an unrestricted chat, no jail here)
   or a page without the app's bridge keeps the runtime of its mode. The
   card says "filtered" for a chat in Code mode in the sandboxed home even
   before its proxy opens: nothing of it runs elsewhere.
4. **Code mode stops in order** (audit D8): while it stops
   (`code_runtime::stopping`), its runtime is not started again and its
   messages are refused; the conversation is given back, then the record
   removed. A drop of a Code mode runtime's socket concerns its chat alone:
   the shared runtime's recovery, which re-marks every chat's pending
   approvals, is no longer started for it.
5. **The trust of one home** (audit D10): each run's home has its own
   config, shaped by its own folder's trust; nothing of a Code mode chat
   holds back the shared runtime any more, and nothing is left to relax.
   The registry of the first pass is removed.
6. **A dead runtime frees its place** (audit D12, `purge_dead` before the
   count); the bound itself is tested (`two_runtimes_at_most`).
7. **Its caches are its home's** (audit D11): the window cache and the
   catalog cache are written in the run's home, read by its runtime alone.

**Measured (2026-11-16, offline, free).** The pinned runtime in a run's own
home, under its Code mode profile, its run's proxy and ledger, the app's
config pointed at a played model, one turn of every tool: the terminal's
`cat` and writes of the sandboxed home's `state.db`, another run's
`state.db`, the shared home's and the shared proxy's coordinates refused;
the conversation search shows no other chat; the notes refused; a program
ignoring the proxy stopped by the kernel; a page asked of `example.org`
refused by the run's proxy, its row in the ledger, and **no other row: the
runtime itself contacted nothing**. Ready in 1.2 s, its group 130 MiB at
start, 230 MiB after the turn (unchanged by its own home). The completion
proxy answers the listing and refuses (404) the notes, calendar, health,
finance, web, media and memory routes with the run's own token.

**The second campaign** (on a copy of the tree, the reaper's barrier checked
by `cmp` before and after each mutant): 16 mutants, 15 killed. The
audit's C (a third runtime admitted), its D in this pass's form (a run's
config shaped as trusted whatever its folder), its E (the notes' server's
network open), and one per point: the sandboxed home reopened to a Code
mode runtime, other builds' data open, the shared coordinates given to it,
a completion proxy route opened, the read-only scope ignored, an
unfollowed run routed to the shared runtime, the secret conversations'
list refused to the server, no eviction in the relay's waiting room, any
program run by the server, a stopping Code mode routed anyway, a dead
runtime kept in the count. Two webview mutants are killed too (a refusal
swallowed, a Code mode runtime's drop starting the shared recovery). One
survives, and is equivalent: `create_note` added to the read-only list is
still refused, since the read-only scope also clears the proxy's
coordinates, without which no write tool runs; the scope ignored as a
whole is killed. Two tests of the first try were wrong and are corrected
(a probe run from a working folder the server's profile refuses, an
`ls` that read it): each now checks that its probe works first.

## Addendum 2026-11-16: a closed list of fields, a relay per runtime (lot C4.1b, third pass)

The counter-audit found the run's completion proxy relaying the request
body as it came (M1): `venice_parameters` (`enable_web_search`,
`enable_web_scraping`) passed, so a command with the run's token could have
the provider read any address, outside the run's list and its ledger, its
data in the address, and pay for the search.

**Decision.**

1. **A closed list of fields** (`completion_fields.rs`), as the Anthropic
   passthrough keeps its own: a top-level field off the list is removed by
   name (logged); a tool that is not a `function` is removed and a
   function keeps its own keys; `stream_options` and `reasoning` keep
   theirs; a content part read from an address (an `image_url` that is not
   a `data:` URL, a file by address or id, audio by address) is refused
   with a 400, since removing it would change what was asked. It applies to
   every completion proxy of a run (the app's Code mode runtimes and the
   CLI's). Tested offline against a played backend: what reaches it holds
   the listed fields alone.
2. **The proxy of one home reads its marks for that home** (M3): a Code
   mode runtime's completion proxy knows the home it serves and never reads
   the home a request names; the conversation's secret mark is carried into
   the run's home at take in, before any request (a compression on resuming
   a long conversation is held as its turns are), and back at give back.
3. **A relay per runtime** (M2): each Code mode runtime's notes' relay has
   its own listener and waiting room, closed with the runtime; its jail's
   network names that port and no other. Measured: a jail churning silent
   connections on its own relay refuses none of 53 greetings of another
   runtime, each taking 60 ms to greet; with one waiting room for both (the
   campaign's mutant), all 53 are refused. (The audit's 31 of 53 also
   counted connections that could not open at all: its flood, unbounded,
   took the machine's ephemeral ports; ADR-0140 addendum of the same day.)

## Addendum 2026-11-16: a run's proxy reads no identity in a request, its messages a closed list (lot C4.1b, fourth pass)

The counter-audit of the third pass (8.5/10) found the run's proxy still
reading the conversation from the request (M-1): the home came from the
app, but the session from `x-subrosa-secret-session`, which the jail
writes; a request naming a made-up session was not held, so a command
could send its own conversation's secret content, rephrased, to a model
outside a TEE. It also found the content parts, a message's keys and
`tool_choice` outside the closed list (B1).

**Decision.**

1. **A run's proxy holds by what the app knows** (`provider_proxy::RunScope`,
   `secret_sessions::run_refusal`): its home and its conversation's
   session, given at its start. When that session is marked (wherever), it
   is marked in the run's home too, and every request of the home is then
   held for a model in a TEE, as one naming no conversation is; the
   session, received sessions and home a request names are never read. The
   code service files a Code mode run's secret marks in the home the app
   made for it (`code_runtime::home_of_run`), whatever home its plugin
   names. Tested: a made-up session and another home in the headers, the
   conversation marked through a compression in its home or through its own
   session marked elsewhere: refused (403).
2. **The messages are a closed list** (`completion_fields`): a message keeps
   `role`, `content`, `name`, `tool_calls`, `tool_call_id` and a text
   `reasoning_content`, any other key REMOVED; a content part is `text`,
   `image_url` in `data:` or `input_audio` as data, each with its own keys,
   and a part of any other type REFUSES the request (removing it would
   change what was asked); a history's tool call that is not a function is
   removed; `tool_choice` is `auto`, `none`, `required` or a function the
   request declares, anything else refused. The model suffix of the audit
   (`m:enable_web_search=on`) is left as it was: refuted by the audit, the
   sidecar admits only priced model ids.

**Follow-up of the same day (counter-audit of the fourth pass, 9.0/10).**
The code CLI started its proxy without its run's scope, so it kept reading
the session from a request: a made-up session was not held (502, the
request went on to the sidecar). It now starts it as the app does
(`code::cli::run::cli_completion_proxy`): the CLI's home and its
conversation, the CLI's to say, and the run's secret marks filed in that
home by the code service (`code_runtime::file_run_home`), whatever home its
plugin names. Tested by the CLI's proxy with the audit's six header
variants (none, a made-up session, with another home, an empty one, in
capitals, twice), for a conversation marked in its home and for one whose
session is marked elsewhere: all refused (403). A message's role is now a
closed list too: `system`, `developer`, `user`, `assistant`, `tool`; any
other refuses the request. `developer` is needed: the runtime writes it for
the system message of a model whose name says GPT-5 or Codex
(`agent/transports/chat_completions.py`).

## Addendum 2026-11-16: the engine's log through a pipe (merge of C4.1b and C4.3)

C4.1b closes the data folder to the jail, reads and writes. C4.3 gave the
engine its log, `code-cli/claude-code.log` in that folder, as its standard
error. Node checks its standard streams at its start, and the jail now
refused that check on a file of the closed folder: the engine aborted
before its first line (the gate's `code_acp_cli`, 7 of 7 failed). The
engine's standard error is now a pipe the CLI copies to the same log,
outside the jail, drained to its end whatever happens to the file. The
folder stays closed.


## Addendum 2026-11-17: opencode is a run too (lot C4.4)

opencode (`opencode acp`) is started as Claude Code is (the C4.3 addendum):
under the CLI's profile with a home of its own (`<data>/code-cli/opencode`,
closed but for its state folders; its profile `opencode-sandbox.sb`), the
working folder granted, entered in its run with a mark of its own, its
network the run's proxy, the profile's last rules allowing two loopback
ports only, the egress proxy's and the run's **completion proxy**'s (ADR-0128
addendum of the same date: its model is reached there, with the run's
token). Its environment is the closed list plus its own switches and the
app's configuration; `HOME` and the four XDG folders are the run's own, so
nothing of the person's opencode setup is read.

What opencode 1.19.5 contacts by itself, measured on 2026-11-17 against a
played model and a refusing proxy that wrote down every host it was asked
for, before the switches: `models.opencode.ai` (the model catalog, every
hour, also at start) and `registry.npmjs.org` (the npm install of
`@opencode-ai/plugin` in every configuration folder, and package plugins).
With the switches (`OPENCODE_DISABLE_MODELS_FETCH`, `OPENCODE_DISABLE_AUTOUPDATE`,
`OPENCODE_DISABLE_DEFAULT_PLUGINS`, `OPENCODE_PURE`, `OPENCODE_DISABLE_LSP_DOWNLOAD`,
`OPENCODE_DISABLE_EMBEDDED_WEB_UI`), the configuration (`share: disabled`,
`autoupdate: false`, `lsp: false`, `formatter: false`, no MCP, no plugin) and
the configuration folder the app writes read-only with the package already
listed: **no host at all**. Its provider package (`@ai-sdk/openai-compatible`)
is in the binary: nothing is downloaded to reach the model. Nothing is
added to `DECLARED_EGRESS`: what remains of its traffic is its model's,
on the loopback, through the completion proxy, and the run's backend's,
to the operator, already declared.

Measured on the real bench of the same day (`kimi-k2-7-code`, a smoke run
and two passes of five terminal tasks, 11 runs): **0 `code egress` row**.
The P4 gate (no undeclared host in the ledger) is met for opencode on this
measure. Its local server (`opencode acp` drives its own HTTP API) listens
on a loopback port the CLI picks and the profile grants both ways, behind a
random password of the run's (`OPENCODE_SERVER_PASSWORD`).

**Second pass, 2026-11-17.** The engine's profile refuses to read the
machine's opencode configuration (`/Library/Application Support/opencode`,
`ai.opencode.managed.plist` under `/Library/Managed Preferences`), before
its network section. The run's commands no longer hold the local server's
password: on the run's loopback ports they reach the egress proxy and the
two local servers, each refusing a request without its credential. A port
scan by a command is recorded by the egress proxy as malformed requests
(host `-`, status 400): refusals, nothing opened.
