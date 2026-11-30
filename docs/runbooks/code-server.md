# Runbook: the code CLI as a service on your own machine

Lot C6.4 of the code plan ([ADR-0130](../adr/0130-a-run-is-supervised-through-a-sealed-mirror-not-a-socket.md),
addendum of 2026-11-18). `subrosa-code serve` turns a Mac, a NUC or a VPS of
yours into a machine that takes code runs, while your phone follows each run
and answers its approvals. No virtual machine of Sub Rosa's is involved, and
your code never leaves your machine.

What it is, in one paragraph: one process per data folder, with **no
inbound connection**. It listens on nothing (a run's own servers, as under
`subrosa-code run`, are on the loopback only); it speaks to two services it
names in its journal at start (your account service, over HTTPS, and Carpe
Diem, through the run's own backend), and refuses to start when either is
not an `https` origin. It holds the account's driver (sealed rows, the long
wait of ADR-0109), the approvals desk of C6.2, and a queue of runs you
submit on the machine. The phone sees each run's mirror and answers what it
waits on, through the same sealed rows; nothing reaches the machine but what
its own driver fetched.

## What you need

- The `subrosa-code` binary for the machine, built with `--features code-cli`
  (`cargo build --release --features code-cli --bin subrosa-code` in
  `src-tauri/`), and the `june` backend binary of `june-api/` for the same
  platform (the run starts it; set `SUBROSA_JUNE_API_BIN` to it when it is not
  next to `subrosa-code`).
- The pinned Hermes runtime for the platform, built by
  `scripts/bundle-hermes-runtime.sh` (on Linux the script stops at its
  "no symlinks" gate, which only matters for the macOS app bundle; the
  launcher it writes next is `#!/bin/sh` + `exec "$here/python/current/bin/python3.11" -m hermes_cli.main "$@"`).
  Name its `bin/hermes` in `JUNE_HERMES_COMMAND`.
- **Linux only, a debt**: the binary is compiled from the app's library and
  keeps the GTK and WebKit libraries in its dynamic dependencies (it never
  calls them, but they load when the service starts and stay outside apt's
  security updates). The target is a CLI built without the Tauri library.
  On a Debian 12 server that does not have them, put the missing ones in a
  `lib/` folder next to the binary and set its RPATH to `$ORIGIN/lib`
  (`patchelf --force-rpath --set-rpath '$ORIGIN/lib'`); nothing has to be
  installed on the host. On the NUC trial that was 27 libraries, 135 MiB.
  Building inside a disposable `rust:1.96-bookworm` container (with
  `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev
  librsvg2-dev libasound2-dev libssl-dev pkg-config`) leaves the host as it
  was; `cargo update -p rust-ini --precise 0.21.1` in the container's copy is
  needed until the lockfile carries it (the Linux deep-link plugin does not
  build with 0.21.3).
- A Sub Rosa account with a vault, and a phone of yours with the app (1.98.0
  or later on every device of the account: mirrors and approvals wait for
  every app to read them).

## The sandbox, said honestly

**On Linux, read this first.** This build has no jail for Linux. A run of
`serve --unsandboxed-runs` works with every right of the service's user: it
can rewrite the service's database (its run rows, its approval records, the
sandbox mark itself), read the secret store (the Carpe Diem key, the account
session, the vault key that opens your whole account), and reach any host.
The "without a sandbox" label the phone shows is the machine's own word,
which that machine's agent can rewrite: it is a warning, not a guarantee.
Run on such a machine only work you would run in a terminal there yourself,
with a Carpe Diem key you can revoke without regret. A second Unix user for
the runs is not done (see the ADR-0130 addendum of 2026-11-18, pass 2): the
service would need the right to change user (root, or a privileged helper),
which widens what an attacker of the service gets; a bubblewrap jail is the
follow-up.

| Machine | What jails the agent | What `serve` does |
|---|---|---|
| Mac | the Seatbelt jail of ADR-0140 and the run's egress proxy (ADR-0127) | runs as `subrosa-code run` does |
| Linux (NUC, VPS) | **nothing**: no Seatbelt, and this build has no bubblewrap or Landlock jail | runs **nothing** unless started with `--unsandboxed-runs` |
| Windows | nothing | the same; `serve` is not offered there yet (no service unit) |

A run without a sandbox is labelled so everywhere: the CLI says "Running
WITHOUT an OS sandbox", the run's `run.started` event says `sandboxed: false`,
its row and its mirror carry `sandboxed = 0` (migration 089), and the phone
shows it. The code rules then ask about everything they would let run only
under a jail (`git add`, `cargo build`…), plan mode is refused (it is
read-only only because of the jail), and auto mode does not exist. **Without
a sandbox the agent has the rights of the service's user**: it can read the
library, the queue, and the secret store below (the account's session, the
vault key, the Carpe Diem key), and reach any host. That is why the service
runs as a dedicated user that owns nothing else, why `--unsandboxed-runs` is
a deliberate word in the unit, and why the key on such a machine should be a
key you can revoke at Carpe Diem without regret. A bubblewrap jail for Linux
is a follow-up, not something this build has.

## Where the secrets live

Not in the keychain, on any platform: a service of the same account on a Mac
where the app runs would share the app's keychain slots and write over its
session and key. `serve` and its commands keep every secret in
`<data folder>/server-secrets/`, a folder created `0700`, one file `0600` per
secret, named by a hash (the names say no account and no server), written
beside its place then renamed, never through a link. A folder or a file that
another user owns, or that group or others may read, is refused and the
command fails closed. The files are not encrypted (the key would sit beside
them): what protects them at rest is the disk's encryption, which you should
have on a server.

The Carpe Diem key, the least exposed way first:

1. **From the vault** (`subrosa-code account restore-key`): the key you
   already put in the vault comes down after the machine was admitted to it,
   checked against Carpe Diem's free `/credits` first. Never typed, never in
   an argument, an environment or a log.
2. **For a machine without an account** (no phone supervision then): a
   systemd credential, `LoadCredentialEncrypted=carpe-diem-key:/etc/subrosa-code/carpe-diem-key.cred`
   (made with `systemd-creds encrypt --with-key=tpm2` where a TPM exists, as
   on the NUC), or `LoadCredential=` on a root-only `0600` file. The service
   reads `$CREDENTIALS_DIRECTORY/carpe-diem-key`; systemd shows it to this
   unit only.

Never an environment variable of the unit: `SUBROSA_DEV_API_KEY` works for a
one-off `subrosa-code run` (the CLI scrubs it from its own environment block),
not for a service.

## Install on a NUC or a VPS (systemd)

As root, once:

```sh
useradd --system --home-dir /var/lib/subrosa-code --no-create-home \
  --shell /usr/sbin/nologin subrosa-code
install -d -o root -g root -m 755 /opt/subrosa-code/bin
# the binary, its lib/ folder (Linux), the june backend, the Hermes bundle:
#   /opt/subrosa-code/bin/subrosa-code, /opt/subrosa-code/bin/lib/,
#   /opt/subrosa-code/bin/june, /opt/subrosa-code/hermes/
install -d -o subrosa-code -g subrosa-code -m 700 /srv/subrosa-code
```

`/etc/systemd/system/subrosa-code.service` (a system unit running as the
dedicated user: the encrypted credentials of Debian 12's systemd 252 are a
system unit's):

```ini
[Unit]
Description=Sub Rosa code server
After=network-online.target
Wants=network-online.target

[Service]
User=subrosa-code
Group=subrosa-code
StateDirectory=subrosa-code
StateDirectoryMode=0700
WorkingDirectory=/var/lib/subrosa-code
Environment=HOME=/var/lib/subrosa-code
Environment=JUNE_HERMES_COMMAND=/opt/subrosa-code/hermes/bin/hermes
Environment=SUBROSA_JUNE_API_BIN=/opt/subrosa-code/bin/june
ExecStart=/opt/subrosa-code/bin/subrosa-code serve --data-dir /var/lib/subrosa-code/data --unsandboxed-runs
UMask=0077
NoNewPrivileges=yes
PrivateTmp=yes
ProtectSystem=strict
ProtectHome=yes
ReadWritePaths=/var/lib/subrosa-code /srv/subrosa-code
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6
LockPersonality=yes
# No core dump: one would hold the key in clear.
LimitCORE=0
ProtectProc=invisible
PrivateDevices=yes
CapabilityBoundingSet=
RestrictNamespaces=yes
RestrictSUIDSGID=yes
SystemCallFilter=@system-service
KillMode=mixed
TimeoutStopSec=60
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

The hardening lines after `LockPersonality` follow the lot's audit and were
not run on the NUC (the trial ran with the lines above them); check the
first run's journal after adding them. Then `systemctl daemon-reload`. Nothing here listens, so no firewall rule,
no reverse proxy, no certificate and no port is involved. **On the NUC, never
touch port 443** (the Tailscale Funnel of videomaker) **nor the services of
the user `hermes`** (the budget bot): this unit uses neither.

## Admit the machine to your account (once)

Every command runs as the service's user, with `--data-dir
/var/lib/subrosa-code/data` (below, `S="runuser -u subrosa-code -- /opt/subrosa-code/bin/subrosa-code"`
and `D="--data-dir /var/lib/subrosa-code/data"`):

1. `$S account configure https://<your account service> $D`
2. `$S account login --name "Code server (nuc)" $D`: open the address it
   prints on a device where you are signed in and enter its code.
3. `$S account pair $D`: it prints a one-use code (five minutes). On a device
   where your vault is open, choose Add a device and enter it. That is the
   admission of ADR-0050: the vault key travels sealed under the code's
   secret; the service never sees it, and no secret is copied by hand.
4. `$S account enable $D`, then `$S account restore-key $D`.
5. `systemctl start subrosa-code` (and `enable` if it should start at boot).
6. On the phone, set up approvals (Face ID makes its key). On the machine,
   `$S approvals keys $D` lists the key; `$S approvals accept <key id> $D`,
   **typed at the machine's terminal** (a pipe is refused), shows the
   fingerprint with four groups hidden, at places drawn now, and asks you to
   type those four as the phone shows them. Until a key is accepted here,
   nothing is answered from the phone.

## Run, follow, approve

On the machine: `$S submit --dir /srv/subrosa-code/<project> --model <id>
--budget <usd> --prompt-file <file> $D` (the options of `subrosa-code
run`; a prompt file, not `--prompt`, which every user of the machine reads
in the process list). It prints the job and its log (one JSON line per event,
`<data>/code-cli/serve/logs/<job>.jsonl`, owner only). `$S jobs $D` lists the
queue. The phone shows the run's mirror (status, phase, steps, cost; the run's
row and its sandbox mark are written before its first tool, and its mirror
leaves at once) and every approval the code rules ask;
it answers once or refuses. An approval the phone cannot be shown whole
(`desk_only`: a long command, an absolute path…) is answered by the run's
`--approvals` policy (deny by default), since a server has no desk; the phone
says so. The runtime waits 45 minutes for the phone; silence is a refusal.

Runs of an external engine (Claude Code, opencode) are not answered from the
phone in this lot: their permission is decided at once by the rules and the
standing policy, and they run only under the macOS jail.

## Restart, update, stop

- **A restart** (or a crash, or a reboot) finds what was running closed: the
  job `interrupted`, its run `interrupted` and its mirror ended, so the phone
  does not show it running forever. It is never run again on its own (a turn
  already spent money and may have run commands): `submit --resume <run id>`
  is yours to type. Jobs still `queued` start.
- **Update**: `systemctl stop subrosa-code`, replace the binary (and the
  Hermes bundle when the pin moved), `systemctl start subrosa-code`. The
  library migrates itself at start.
- **Stop**: `systemctl stop subrosa-code` (SIGTERM interrupts the turn, which
  closes cleanly; `KillMode=mixed` stops what is left).

## Revoke the machine

From another device: Settings, Devices, revoke it. That blocks its sessions
at once. Under ADR-0050 a revoked machine keeps the vault root it holds, and
the Carpe Diem key stored on it stays valid at Carpe Diem: if the machine is
lost or compromised, replace that key at Carpe Diem too. (If it is the phone
that is lost, revoke its approval key: a key accepted on the machine stops
counting once its row or the trust table says revoked.) On the machine itself: `$S account logout $D` removes the session, the
device secret, the vault key and the stored Carpe Diem key, and tells the
service (or keeps the farewell for the next sign-in when offline).

## What stays on the disk

Under `/var/lib/subrosa-code/data`: the library (`notes.sqlite3`: run rows,
mirrors, approval records, and the `artifact` rows the account sent, never
your notes or chats: a server pulls that class only), `server-secrets/`
(until `logout`), `code-cli/` (each run's state, the Hermes home, the step
timeline's store, the queue and the logs), and under `/srv/subrosa-code` your
projects. Uninstalling: `systemctl disable --now subrosa-code`, remove the
unit, `logout` first, then `rm -rf /var/lib/subrosa-code /opt/subrosa-code
/etc/subrosa-code` (the credential file, when there is one) and `userdel
subrosa-code`.

## On a Mac (launchd, your user)

The app already supervises its own runs. A Mac that should take runs while
the app is closed runs `serve` with **its own** data folder, its own device
of the account. Without `--data-dir`, every service command uses
`~/Library/Application Support/xyz.carpediem.subrosa.code-server` (on Linux
`~/.local/share/xyz.carpediem.subrosa.code-server`; a debug build's ends in
`-dev.code-server`), never the app's: any folder named after the app
(`xyz.carpediem.subrosa…`, even through a link) is refused, and so is any
folder that already holds files without the service's mark
(`subrosa-code-service`, written when the service takes an empty folder).
`~/Library/LaunchAgents/xyz.carpediem.subrosa.code-server.plist` with
`ProgramArguments` = `subrosa-code serve`, `Umask` = `63` (0077), `RunAtLoad`, `KeepAlive`, and
`EnvironmentVariables` for `JUNE_HERMES_COMMAND` and `SUBROSA_JUNE_API_BIN`;
`launchctl bootstrap gui/$(id -u) <plist>`. The jail of ADR-0140 applies, so
`--unsandboxed-runs` is not needed. Admission is the same commands.

## The trial of 2026-11-18 (lot C6.4)

Run on the NUC with a debug build, the repository's played model
(`tests/fixtures/code_guard_backend.py`) and a fake journal service on the
build Mac's loopback, reached by an SSH tunnel the Mac opened (the NUC's
`sshd` listened on `127.0.0.1:47310` for the trial; nothing reachable from
outside). Device-code sign-in, pairing (the code handed to the "phone"), the
key accepted by typing four groups (a wrong set refused, a pipe refused), a
run submitted: the phone saw the mirror `working`, then `waiting` with
`sandboxed=0` and the request `git init`, answered `once`; the run received
it as `approval.resolved by phone` about 0.3 to 0.6 s after the request was
written, and completed. A `SIGKILL` of the whole unit in the middle of a run,
then a start: the job and the run closed `interrupted`, the mirror ended on
the phone. `ss -ltnp` during a run: only `127.0.0.1` sockets of the service,
its backend and its runtime; after uninstalling, identical to before. The
journal service saw only `artifact` revisions, no path, no key. Everything
was removed afterwards. **The two-hour run from a real iPhone, with a real
key and account, is Morgan's to do** (gate of idea 9).
