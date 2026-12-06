# `subrosa-code`: a code run without a window

`subrosa-code run` runs Sub Rosa's agent on a folder, with no app window, and
writes what happens as JSON lines on stdout: one [code event](adr/0123-code-events-are-one-neutral-contract-with-two-adapters.md)
per line. It is what the code bench (C0.1), the GitHub workflow (C5.2) and the
server mode (C6.4) are built on. Diagnostics go to stderr; stdout carries
events only.

## Build

The binary is behind a Cargo feature, so the app bundle never includes it:

```sh
cd src-tauri
cargo build --features code-cli --bin subrosa-code            # debug
cargo build --release --features code-cli --bin subrosa-code  # release
```

It needs what the app already installed: the Hermes runtime under the data
folder (`<data>/hermes-runtime`, written the first time Sub Rosa starts the
agent) and the `june` backend.

- A **debug** build uses the debug data folder (`…/xyz.carpediem.subrosa-dev`)
  and runs `june-api/target/debug/june`, or `cargo run -p june` from
  `june-api/` when there is none. Set `SUBROSA_JUNE_API_BIN` to a built `june`
  to skip that (`$CARGO_TARGET_DIR/debug/june` when the target folder is
  shared).
- A **release** build uses the app's data folder and looks for `june-api`
  beside itself, with `config.toml` in `../Resources` (the app bundle's
  layout) or beside the binary. `SUBROSA_JUNE_API_BIN` overrides the program.

## Run

```sh
subrosa-code run --dir ~/src/project --model kimi-k2-7-code --budget 0.50 \
  --prompt "Add a --verbose flag to the CLI and a test for it"
```

| Option | Meaning |
|---|---|
| `--dir <folder>` | The folder the run works in. Refused like a Code mode folder: not a system folder, not the app's data folder, nothing that holds a credential store. |
| `--model <id>` | A Carpe Diem model id. |
| `--mode build\|plan\|auto` | `auto` (lot C8.1, ADR-0141) is `build` with a judge in Carpe Diem's TEE answering what the rules would ask: it needs the jail, the run's network filter, a trusted folder (`--trust-folder`) and a key, refuses to start without them, and works with the Hermes engine only. `build` (default) may change the folder. `plan` keeps it read-only: the folder is not granted to the write jail and is denied by name at the end of the profile (so a folder under `/tmp` or `$TMPDIR` stays read-only too), and the agent answers with a plan. Plan mode needs the jail and refuses to start without it. It protects the local disk only: the network stays open, so a command that changes something elsewhere (a `git push`, an API call) is still possible when `--approvals once` lets a flagged command through. |
| `--budget <usd>` | The run budget, in dollars, required for a new run (at most 100). |
| `--resume <run_id>` | A new turn on an earlier run's Hermes session. The folder and the model stay the run's; the mode and the budget may change. |
| `--prompt <text>` / `--prompt-file <path>` | What to do. `--prompt-file -` reads stdin. |
| `--data-dir <folder>` | The app's data folder, when not this build's default. |
| `--engine hermes\|claude-code\|opencode` | Who does the work, chosen per run (lots C4.3 to C4.5, ADR-0128 addenda). `hermes` (default) is Sub Rosa's agent. `claude-code` drives Claude Code through its ACP adapter, which you install with npm (`@agentclientprotocol/claude-agent-acp`, 0.107.0 or later) and name in `SUBROSA_CLAUDE_AGENT_ACP` (and `node` in `SUBROSA_NODE`, else the first on `PATH`). It runs under the same jail and egress proxy, reads none of its own settings, asks for every tool (the code rules, the folder's trust and its hooks answer, refusing first; what they ask follows `--approvals`), cannot skip its permissions, and reaches Carpe Diem only through the app's passthrough with the run's token: your key never enters it. The model sees six tools only (`Bash`, `Read`, `Edit`, `Write`, `NotebookEdit`, `Agent`); the session stays in its default permission mode; if the CLI dies, a watch it left outside the sandbox stops the engine and what it started. A new run only, build mode, a trusted folder (`--trust-folder`), macOS. `opencode` runs `opencode acp` (1.19.5 or later; `opencode` on `PATH`, or its binary or package folder in `SUBROSA_OPENCODE`), under the same jail and egress proxy: its model is the run's completion proxy, with the run's token and the run's backend (your key never enters it), its whole configuration is the app's (`OPENCODE_CONFIG_CONTENT`; the project's `opencode.json`, `.opencode/` and your own `~/.config/opencode` are never read; a trusted folder's `AGENTS.md` comes through the app), the model sees four tools (`bash`, `read`, `edit`, `write`), the session stays in the `build` agent with the run's model, and its catalog download, updater, plugins and sharing are off. A prompt that starts with `/` (an opencode command) is refused. `subrosa-code engines` lists what is installed (one JSON line per engine: `engine`, `available`, `default`, `version`, `path`, `reason`); Hermes is the default. |
| `--approvals deny\|once\|checks` | What a command the runtime flags gets, since no one is there to answer: `deny` (default), `once`, or `checks`, which allows the folder's detected checks and project formatters (`run_checks`, rules `plugin_rule:subrosa_checks:` and `plugin_rule:subrosa_format:`) once each and denies everything else like `deny`. Under `deny` the run is not offered `run_checks` at all (its server gets no working folder): a check refused by the policy must not read to the agent as refused by a person, whose refusal it never works around. The bench runs with `checks`. |
| `--trust-folder` | You trust the folder as it is now (project trust, ADR-0126 addendum of 2026-11-07): the answer is kept beside the CLI's home before the runtime starts, so the project's code rules count, its builds, tests and scripts run in the sandbox without asking, and git and the language servers run as usual. Without it, those ask, git runs none of the repository's hooks, filters or drivers, and the language servers are off. Refused for a folder that brings more than Sub Rosa can check. The bench passes it: its tasks' folders are trusted by construction. |
| `--allow-host <name>` | Under the sandbox a run reaches the network only through a proxy of its own (lot C4.1, ADR-0127), which opens only its list: this exact host too, for this invocation (repeat for more). Loopback, private and link-local addresses, reserved names and a name that resolves to one of them stay refused. Every connection has its rows in the egress ledger (`code egress <run> ...`), its decision written before it opens; a ledger that cannot be written refuses every connection and fails the run. The list filters connections by name and by address: behind a shared front (a CDN) it does not guarantee the final site, which the encrypted connection names. |
| `--pass-env <NAME>` | Under the sandbox the run's environment is a closed list (who you are, locale, terminal, temp folder, `SHELL`, and what the app sets): this variable of yours too, as it is (repeat for more). A value that holds a provider key never passes, and a name a secret wears (`*TOKEN*`, `*KEY*`, `*SECRET*`, `*PASSWORD*`, `*AUTH*`, `*CREDENTIAL*`, the secret files' list of words) is refused: use `--mask-env`. |
| `--mask-env <NAME>` | This variable too, but only as a stand-in that authenticates nothing: its value never enters the sandbox (repeat for more). The proxy refuses a stand-in it can read (a plain HTTP request), as written, in capitals, percent-encoded or in base64; it never puts the real value back. |

Exit codes: `0` completed, `1` failed, `2` usage, `3` budget reached, `130`
interrupted. A first Ctrl-C or SIGTERM interrupts the turn and gives it up to
15 seconds to close; a second one stops the run at once. Either way the
backend and the runtime are stopped, and a run that crashed before stopping
them has them stopped by the next run in the same data folder (their pids are
recorded in `june-api.pid` and `hermes.pid`, and a process is stopped only if
it still runs the recorded program and nothing else owns it).

### The key

`SUBROSA_DEV_API_KEY=cdm_…` first, in every build, without reading the
keychain: a keychain prompt would hang a run no one watches, and a CI runner or
a server has no keychain. Otherwise the key the app stored (the debug keychain
for a debug build). The base URL is the app's (`carpe-diem.json`), or the
default.

The variable is taken out of the CLI's environment as soon as it is read,
before any thread or child starts, and its bytes are overwritten first:
`unsetenv` alone leaves the value in the environment block that `ps eww`
reads. The key then reaches the `june` backend on its stdin only, as the
app's sidecar does, and no child inherits a credential-shaped variable
(`child_env::scrub`). Seatbelt cannot help here: measured on macOS 26, its
`process-info*` rules do not cover `KERN_PROCARGS2`, so the jailed agent can
read the environment of any process of the user, which is why the key must
not be in one.

### The budget

What a run spent is what Carpe Diem metered on every completion that went
through the run's own proxy, plus what earlier invocations of the run spent.
A `usage` line reports it as it moves, and the run's state file records it at
the same moment, so a run killed outright resumes from what it had spent.
Once it reaches the budget, a `budget.reached` line is written, the agent is
told to conclude (`session.steer`) and every tool call it makes is refused
with the same instruction, so the turn ends on its answer, which
`run.finished` carries as `remaining` (what it says is left to do); the run
ends with `budget_exceeded`. An agent that keeps calling tools (three refused
calls), takes three more completions or 180 seconds is interrupted (ADR-0124
addendum 2026-10-31).

The budget is a stop line, not a guaranteed ceiling. A completion is metered
when it ends, so the run sees the line only after the completion that crossed
it, and whatever else was in flight then is billed as well: the run can end
over the budget by what was in flight and by the wrap-up's answer. A
completion cut before its usage arrived (an interrupt, a lost connection, a
killed process) may still be
billed by the operator; the run cannot know how much, and `run.finished` then
carries `cost_incomplete: true`. A run killed with `kill -9` writes no
`run.finished` at all and loses the completion it was in.

The run's backend is pointed at the `/v1` rail even when the app's base URL
is the default `/router`: the router streams no usage, so nothing could be
metered (the router's choice of the cheapest market is lost for the run). A
completion read to its end without a usage frame stops the run at once, like
one without a price (`budget_unenforceable`); a stream cut halfway only makes
the cost incomplete.

A completion that comes without the operator's price stops the run: the
budget could not be enforced on it. A free model is priced (at zero) and
runs. Only streamed completions can tell the two apart; a buffered one always
reads as priced, because the backend writes its cost header as 0 when the
operator sent none (Hermes streams every turn).

### The run's guards

The same plugin refuses a repetition: the third call in a row with the same
tool and the same arguments in a turn is not run, the agent is told why, and
a `loop.detected` line is written (`stopped: false`). If the agent goes on,
the fifth stops the turn (`stopped: true`, `run.finished` `failed`). The
runtime's own guardrails keep the values it ships (warnings, no hard stop);
if one is switched on and refuses a call, `loop.detected` carries its code as
`rule`. When the runtime keeps a
result too long for the model in a file, a `tool.output_saved` line gives the
call and the file's path.

## Output

Each line is a `CodeEventLine`: `schema` (1), `run_id`, `seq` (continued across
`--resume`), `at`, and the event's `type` and fields. The types and fields are
in `src/lib/code/events.ts` and `src-tauri/src/code/event.rs`. The stream
always ends with `run.finished`, also when the run failed before it started.

A real run, abridged (the `schema`, `run_id` and `at` of each line left out):

```json
{"seq":1,"type":"run.started","engine":"hermes","model":"kimi-k2-7-code","mode":"build","dir":"/work/e2e","budget_usd":0.02,"resumed":false,"sandboxed":true,"session_id":"20261023_102912_67b49a"}
{"seq":2,"type":"turn.started","turn_id":"turn-1"}
{"seq":3,"type":"message.delta","channel":"reasoning","text":"Simple"}
{"seq":10,"type":"tool.started","call_id":"write_file:0","name":"write_file","kind":"edit","label":"Writing hello.py"}
{"seq":11,"type":"tool.completed","call_id":"write_file:0","name":"write_file","kind":"edit","ok":true,"detail":{"path":"hello.py","edit":{"added":1,"removed":0,"diff":"--- a/hello.py\n+++ b/hello.py\n@@ -0,0 +1 @@\n+print(\"bonjour\")\n"}},"duration_ms":140}
{"seq":12,"type":"usage","input_tokens":11669,"output_tokens":86,"cached_tokens":0,"cost_usd":0.003912,"budget_usd":0.02}
{"seq":16,"type":"terminal.output","call_id":"terminal:0","text":"bonjour","exit_code":0,"truncated":false}
{"seq":44,"type":"message.completed","text":"J'ai créé `hello.py` …","interim":false}
{"seq":45,"type":"turn.finished","turn_id":"turn-1","status":"completed"}
{"seq":47,"type":"run.finished","status":"completed","cost_usd":0.006402,"turns":1}
```

## Steps and rewind

A build run keeps a step timeline (ADR-0124). Each tool call that changed the
folder is a `step.recorded` line right after its `tool.completed`; what changed
between calls is a step too, attributed to a background process the run
started (`"attribution":"background"`) or to the person (`"hand"`). A step
whose files a rewind keeps unless asked lists them in `uncertain`, and says
why in `uncertain_because` (a path its snapshot could not record, or one an
earlier snapshot missed and this step recorded late, `caught_up`). A
`patch`'s `tool.completed` carries the replacement strategy the runtime used
(`detail.edit.strategy`). From a real run (abridged):

```json
{"seq":33,"type":"tool.completed","call_id":"write_file:0","name":"write_file","kind":"edit","ok":true,"detail":{"path":"notes/todo.md","edit":{"added":1,"removed":0}}}
{"seq":34,"type":"step.recorded","step_id":"step-1","call_id":"write_file:0","files":["notes/todo.md"],"attribution":"tool"}
{"seq":39,"type":"tool.completed","call_id":"patch:0","name":"patch","kind":"edit","ok":true,"detail":{"path":"app.py","edit":{"strategy":"exact","added":1,"removed":1}}}
{"seq":40,"type":"step.recorded","step_id":"step-2","call_id":"patch:0","files":["app.py"],"attribution":"tool"}
{"seq":46,"type":"step.recorded","step_id":"step-3","call_id":"terminal:0","files":["out.txt"],"attribution":"tool"}
```

```sh
subrosa-code steps <run_id>               # one JSON line per step, step 0 first
subrosa-code rewind <run_id> --step 0     # the folder as the run found it
subrosa-code rewind <run_id> --step 0 --include-uncertain
```

`rewind` puts back every file the timeline followed as that step had it
(removing what was created since, a shell's output included). A file changed
by hand since the step keeps the person's last version (put back if a call
changed it after them); so does an uncertain change (one made while a
background process of the run lived, or one a call may not have made), unless
`--include-uncertain` is given. It prints what it did (`restored`, `removed`,
`keptByHand`, `keptUncertain`, `refused`, `gone`) and records the return as a
step of its own, so `rewind --step <that step>` undoes it. A link is removed
or replaced, never followed. It refuses to run while a run holds the data
folder, and while another process (the app's Code mode) follows the run's
folder: each followed folder is locked (`<data>/code-timeline/<hash>/live.lock`)
for as long as a run records it. The steps live in the app's database under
the data folder (`code_runs`, `code_run_steps`) and their trees in
`<data>/code-timeline/` (a shadow git store per folder: the person's
repository is only read, lent per command and running none of the programs
its configuration names; a blob it lent that a step needs is copied in).
Ignored files (the repository's rules and the person's global ignore file)
and untracked files over 10 MiB are outside the timeline. All the stores
together stay under 2 GiB: the app and the CLI each run a maintenance pass
when a run starts and ends, which drops the oldest runs' steps first and
never those of a run a process follows.

A call that changed a nested repository whose branch or commit moved during
that call is undone by default, and named. `rewind --keep-moved-repos` keeps
what that call changed instead.

The `timeline` commands repair what a rewind left behind. Each takes
`--data-dir <folder>`:

```sh
subrosa-code timeline kept <run_id>                     # the versions a rewind kept aside
subrosa-code timeline restore-kept <run_id> --kept <id>
subrosa-code timeline set-aside-journal <run_id>
subrosa-code timeline confirm-git <run_id>
subrosa-code timeline discard-git <run_id> <path> [--unknown-origin]
subrosa-code timeline set-aside-discard <run_id> <id>
```

- `kept` lists the versions a rewind kept aside in the store: a version it
  found where it wrote, that nothing else holds.
- `restore-kept --kept <id>` puts one of them back at its name. What stands
  there first is kept aside in turn. `--kept` is required.
- `set-aside-journal` sets aside the record of a stopped rewind that cannot
  be read, once you kept or deleted the files it set aside. The folder's
  rewind works again, and those files are recorded as ordinary files.
- `confirm-git` confirms that the repository at `.git` now (and each nested
  repository's) is yours, after it was moved, replaced or never verified.
  The folder's rewind works again.
- `discard-git <path>` removes a `.git` that appeared during the work and is
  not yours (a rewind never removes one). It is archived in the timeline
  first. A `.git` that may have been there before the run is refused unless
  `--unknown-origin` is given too, as a second confirmation.
- `set-aside-discard <id>` sets aside the record of a `discard-git` that
  cannot be read (the id a step names). What it covered becomes an ordinary
  folder of the timeline, named once.

## Where things are

Under `<data>/code-cli/`. Everything there is outside the agent's write jail
except the working state of `hermes/`, the runtime's own home. The run is
jailed like the app's sandboxed runtime (ADR-0140): the home is closed as a
whole and only its `workspace/`, `sessions/`, `logs/`, `cache/`, `lsp/`,
images and session database are reopened, so `config.yaml`, `SOUL.md`,
`.env`, the plugins and the guard's ledger are the CLI's alone:

- `runs/<run_id>.json`: the run's state (folder, model, mode, budget, spent,
  Hermes session, last line number). `--resume` reads it.
- `hermes/` (its working state writable by the agent): the CLI's own Hermes home, apart from the
  app's (the app rewrites its home's `config.yaml` with its own proxy port at
  every start). Its `logs/dashboard.log` holds the runtime's output. Its
  `cache/` holds the run's package caches, Cargo home and Cargo target
  folders (`cache/cargo-target/<folder>-<hash>`, so `./target` stays
  untouched), and `lsp/subrosa/` the language servers preinstalled in the
  background at each start (`logs/lsp-preinstall.log`). See ADR-0125.
  Its `subrosa-code/` holds, for an instant at each start, the coordinates
  of the code service for that runtime (owner only): the plugin reads the
  file when it loads and deletes it (ADR-0124 addendum).
- `code-toolchain/hermes/typescript-lsp`: the TypeScript language-server
  launcher Hermes runs, one per home (outside what the jail may write).
- `hermes-sandbox.sb`: the Seatbelt profile of the last run.
- `june-api.log`: the backend's log.
- `june-api.pid`, `hermes.pid`: the processes the current run started, for
  the next run to stop if this one crashed.
- `run.lock`: one run at a time per data folder, an advisory `flock` the
  system releases when the run's process ends, crash included (on Windows, a
  plain file: delete it by hand after a crash).

The app's runtime folder (`<data>/hermes-runtime`, the venv the app itself
runs) is read and executed by a code run but never writable from it, in
either mode: an injected instruction must not change code the app will run
later.

## What the agent is told

`hermes/SOUL.md` is rewritten at every start: the app's identity paragraph,
what an unattended code run is, the sandbox section when the jail is on, then
the code notes for the run's model family from `src-tauri/src/code/prompts/`
(the same source the app's Code mode adds to each message). The notes pick
the edit format the family was trained on (V4A `patch` for the GPT and Codex
models, search and replace for the others) and end on when to stop; a plan
run gets a plan ending instead. Their first line names the version and the
family, `<!-- Sub Rosa code-prompt-v9, family kimi, edits replace -->`, so a
bench result can be traced to the prompt that produced it.

## On a pull request (`/sr`)

`docs/templates/subrosa-code-on-comment.yml` is a GitHub workflow to copy
into **your** repository (`.github/workflows/subrosa-code.yml`); it is not
one of Sub Rosa's own workflows (lot C5.2). A comment that is `/sr` or starts
with `/sr ` on a pull request runs `subrosa-code run` on the pull request's
branch, with the rest of the comment as the request, then commits what the
run changed to that branch and answers on the pull request with the run's
last message.

- **Who may start it** is a closed list, checked twice: the comment's
  `author_association` is exactly `OWNER`, `MEMBER` or `COLLABORATOR`, and
  GitHub's permission API says the author has `admin` or `write` access now.
  Anyone else starts nothing.
- **A fork's pull request never receives the secrets**: the workflow runs
  on `issue_comment` only, never `pull_request_target`, and a fork's branch
  is refused in a first job (`gate`) that reads no secret.
- **The agent never shares a runner with a write token.** The `agent` job
  has `contents: read` only: it runs the CLI and produces data, the run's
  changes as a binary diff against the base commit (computed after a clean
  `.git/config` replaced whatever the agent left, with no hook, monitor,
  filter or attribute) and its answer, as an artifact. It pushes and
  comments nothing. The `publish` job, on a fresh runner, checks out the
  base commit cleanly, never the agent's tree, takes the artifact as data,
  applies the diff with no configuration but its own, commits, pushes and
  answers.
- **The key never reaches the agent.** The repository secret
  `SUBROSA_CDM_KEY` is written to a file only the runner's user reads; the
  run step reads it, deletes the file, and hands it to the CLI alone as
  `SUBROSA_DEV_API_KEY`, which the CLI wipes at its start (see "The key").
  No child of the CLI inherits a variable whose name or value holds a key.
- **Nothing that holds the key, or steers git or the CI, goes out.** In
  `publish`, the answer and the diff are searched for the key's value and
  for `cdm_` followed by eight letters or digits, and the diff's paths
  against a closed list (`.git/` at any depth, `.github/`, `.gitmodules`,
  `.gitattributes`, `.husky/`, `.githooks/`, `.envrc`, in any case, and
  submodules). On a match, or when that check did not run, nothing is
  pushed, a fixed sentence is posted instead of the answer, and the job
  fails.
- **The comment is data**: written to a file the CLI reads with
  `--prompt-file`, never put into a script.
- **Runners are GitHub-hosted only** (`ubuntu-latest` and `macos-15`, a
  closed list): a self-hosted runner keeps what the agent left for the next
  job. One that must be self-hosted has to be ephemeral, one per job
  (`./config.sh --ephemeral`). The `agent` job installs `subrosa-code` from
  `SUBROSA_CODE_URL`, checked against `SUBROSA_CODE_SHA256`, and refuses to
  run without both: no bundle of the CLI and its agent runtime is published
  yet, so until one is, the person builds it (docs/code-cli.md, "Build")
  and hosts it. `SUBROSA_CODE_MODEL` and `SUBROSA_CODE_BUDGET` set the model
  and the run budget.

`src/test/subrosa-code-workflow.test.ts` holds these rules on the template,
and runs the publishing job's own scripts on a scratch repository.

## Provenance (lot C8.2)

Every run keeps a **provenance journal** (ADR-0131): its start, each step's
writes with the git object of every file, its tool calls, approvals,
completions' metering and errors, appended to only and chained by SHA-256 in
the app's database (`code_run_events`). At the end of a run whose key came
from the keychain, the CLI signs a checkpoint with its own provenance key
(Ed25519, keychain item `xyz.carpediem.subrosa.code-provenance` / `cli`); a
run keyed by `SUBROSA_DEV_API_KEY` never touches the keychain, and its
journal stays unsigned.

    subrosa-code provenance attach <run_id> <commit>   # close the journal on a commit, write its note
    subrosa-code provenance export <run_id>            # the journal up to its last checkpoint
    subrosa-code provenance verify HEAD                # offline: the note of HEAD, in this repository
    subrosa-code provenance verify note.txt --key <base64> --repo <folder>
    subrosa-code provenance keys                       # this device's public keys and fingerprints, for a reviewer

The note lives under `refs/notes/subrosa-provenance` (push it with
`git push origin refs/notes/subrosa-provenance`). `verify` trusts this
device's keys (`<data>/code-provenance/keys.json`), each `--key`, and a
`--trusted` list in the same format; it prints `verified: …` (the run's
engine, mode, models and decisions included) and exits 0; `verified outside
the jail: …` and exits 4 when the journal does not say the run worked in the
jail (this device's own trust does not hold for it then); or `not verified:
line N (seq S): <why> [<code>]` and exits 1 (a journal that lost lines is
`[incomplete]`). Every line it prints is escaped: nothing a note holds can
move the cursor or rewrite the verdict. A third party can check a note
without Sub Rosa: `python3 -I scripts/provenance_verify.py note.txt
--trusted keys.json` (or `--repo <folder> <commit> --key <base64>`), written
from ADR-0131 alone. It checks the
chain, the signature, the continuity, the condensations and, for a commit,
that every file the diff changes is what the journal last recorded (a change
no step declared is refused). Carpe Diem returns no attestation receipt per
completion, so every receipt reads absent: its TEE attests the inference,
not what ran on the Mac, which only the device's signature covers.

A `--data-dir` is made absolute and canonical before anything uses it, so
the app and every run of the CLI find one another's follow locks however
the folder was named. A data folder that does not take file locks (a
network share mounted without locks, for one) is refused at the run's
launch and by `provenance attach`: the journal could not tell a process
that follows a run from one that died (ADR-0131, addendum 2026-11-21).

## The wiki (lot C8.3)

`subrosa-code wiki` reads a folder into the code wiki and answers questions
from it, from a terminal (ADR-0144; the terms are in [CONTEXT.md](../CONTEXT.md),
"Code wiki"). The wiki stays on the device, sealed with the CLI's keychain
key, or with a key of the process alone under
`SUBROSA_CODE_WIKI_EPHEMERAL=1`. Each answer is one JSON line on stdout (or
in `--out`); diagnostics go to stderr.

```sh
subrosa-code wiki status --dir <folder>                     # the wiki as it stands, what a reading would cost
subrosa-code wiki read   --dir <folder> [--model <id>]      # read what changed since the last reading
subrosa-code wiki ask    --dir <folder> --question "Where are the migrations replayed?"
subrosa-code wiki ask    --dir <folder> --questions q.jsonl --out answers.jsonl --map both
subrosa-code wiki forget --dir <folder>                     # forget this key's wiki of the folder
subrosa-code wiki forget --dir <folder> --others [--yes]    # forget the other keys' wikis of it
```

Every action takes `--dir` (required) and `--data-dir <folder>`.

- `status` prints the wiki's state, the files a reading would read and their
  characters, an estimate of its cost and what reading the folder cost so
  far. It needs no Carpe Diem key, and never asks the keychain for the
  wiki's: without that key it knows counts only.
- `read` reads again only the files that changed, and prints the reading
  (files mapped, pages written again, failures, cost). What it left out (a
  file of several names, a file that is not text) is said on stderr.
- `ask` answers `--question <text>`, or each line of `--questions <file>`
  (JSON lines with `id` and `question`; every other field is carried to the
  answer's line as it was). It takes exactly one of the two. `--read` reads
  the folder first. `--map off|on|both` gives the model the repository map:
  `off` by default, `both` answers each question twice, without then with
  it, for the measure of ADR-0144. Each line carries `map` and `answer`, or
  `error` with the failure's code.
- `forget` removes this key's wiki of the folder and prints `{"forgot": …}`.
  `forget --others` forgets the wikis of the same folder under other keys:
  at a terminal it first says how many there are and how much they take,
  and waits for `yes`; without a terminal it refuses unless `--yes` is
  given. `--others` goes with `forget` only, `--yes` with `--others` only.

`read` and `ask` need a key: `SUBROSA_DEV_API_KEY`, else the app's. The
model is `--model <id>`, by default the wiki's own (`e2ee-glm-5-3-flash`).
The exit code is 0 when the action completed, 1 when it failed, 2 for a
usage error.

## What it does not do yet

- Claude Code runs a new run only (no `--resume`), in build mode, in a
  trusted folder, on macOS; opencode comes with C4.4.
- No rewind of the conversation: `rewind` returns the folder only (C2.3).
- No question goes to a person: the `clarify` toolset is off, sudo and secret
  requests are denied, and a flagged command follows `--approvals`.
- No subagents: the `delegation` toolset is off. A delegated task can outlive
  the turn that started it, and the CLI stops everything when the turn ends;
  subagents come back with their own lifecycle in the Code surface (P3).
- Protected mode applies as in the app (`protected-mode.json` is read from
  the app's config folder): quiet hours refuse the run's completions and the
  memory switch is honoured.
- Without the macOS write jail (Linux, Windows, or
  `JUNE_HERMES_DISABLE_SANDBOX=1`), a build run writes anywhere the user can
  and says so on stderr, and plan mode refuses to run.
- The first run in a data folder seeds the CLI's Hermes home (skills, and the
  security scanner the runtime downloads on first use).

## Debugging

`SUBROSA_CODE_TRACE=<file>` appends every raw gateway frame, one per line. It
holds the conversation in clear, so the file is created (or narrowed) to
owner-only (`0600`): keep it local. It is how
`src/lib/code/fixtures/hermes-v0.19-run.frames.json` was recorded.

## As a service (lot C6.4)

`subrosa-code serve` runs the CLI as a service on a machine of yours, with no
inbound connection: `submit` queues a run with the options of `run`, the
phone follows its mirror and answers its approvals, and an approval answered
there is reported `approval.resolved` with `by: "phone"`. The commands
(`serve`, `submit`, `jobs`, `account`, `approvals`), the sandbox on Linux and
where the secrets live: [runbooks/code-server.md](runbooks/code-server.md).

## In an editor (lot C8.7)

`subrosa-code acp --model <id> --budget <usd>` makes Sub Rosa an agent that
an editor starts (Zed, a JetBrains IDE): it speaks the Agent Client Protocol
on stdio, one process per session, each session with that budget, in its own
home and jail ([ADR-0142](adr/0142-an-editor-session-is-a-process-of-its-own.md)).
A folder you have not approved opens read-only; approve it here, never from
the editor:

```sh
subrosa-code trust <folder>                         # where it stands, its fingerprint
subrosa-code trust <folder> --fingerprint <shown>   # trust it as it is now
subrosa-code trust <folder> --fingerprint <shown> --read-only
```

`run` reads the same answer (`--trust-folder` writes it too). The editor's
configuration, what works and what is missing: [code/acp-engine.md](code/acp-engine.md).
