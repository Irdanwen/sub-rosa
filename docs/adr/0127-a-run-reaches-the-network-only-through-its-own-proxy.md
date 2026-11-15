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
