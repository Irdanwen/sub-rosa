# Code: parity with Claude Code, opencode and Codex CLI

What a person can do with a coding tool, and where Sub Rosa stands on each,
row by row. The rows are the fifty capabilities of the 2026-10-23 code plan,
grouped by family; the competitor columns are their documentation and
repositories on that date (Claude Code v2.1.3xx, opencode v1.19.4, Codex CLI).
Each row names the lot that closes it (`C0.1` to `C8.9`), then its pull
request or ADR once shipped.

`src/test/code-parity.test.ts` keeps this file honest: every row has a status
and a reference, every row still open names its lot, and the number of open
rows can only go down (`OPEN_CEILING` in the test). The plan is finished when
that number is zero.

Statuses: `done` (at parity or better, reachable in the shipped build) ·
`hidden` (the embedded runtime does it, but the app neither shows, enables nor
measures it) · `partial` · `todo` · `adapted` (the same need met differently,
said why) · `refused` (not taken, said why) · `external` (the app side is
done; the provider is asked for the rest). Open statuses are `hidden`,
`partial` and `todo`.

Competitor cells: `yes`, `partial`, `no`.

## Work loop

| Capability | Claude Code | opencode | Codex CLI | Status | Where |
|---|---|---|---|---|---|
| Shell with streamed output | yes | yes | yes | hidden | C2.1, C2.4 |
| Background processes that wake the turn | yes | partial | partial | done | ADR-0016 |
| Subagents | yes | yes | yes | partial | C3.3, ADR-0126 (addendum "the project's commands, agents and references": shipped profiles `explore` (read only) and `general` (every tool), and a trusted folder's `agents/*.md`, their tools enforced in the child's session by the plugin; each child's profile and spend in the activity drawer. Open: Hermes 0.19 has one model for every child, so a profile's model is declared, not applied) |
| A team of roles (lead, builder, checks) | partial | no | no | partial | C7.1, C7.2 ready, not wired: five roles as data (`code/team/roles.json`; lead, builder and check author judged by the code service at every `pre_tool_call` once the app binds a session, the strictest role for a team session it did not bind, every silence of the service refused in a team runtime, any team call refused outside Sub Rosa's own runtime; objection and verdict as council seats with no tool), model families from a closed table of the catalog, the `confidential` and `power` compositions with pins refused on a forbidden family, task cards from a council mandate (migration 087, the request word for word, the log appended to only, the cards' budgets within what the run has left). Since C7.3 and C7.4: checks adopted by the app from the check author's staging block (a static gate as a first filter; step 0 in the jail, a red read only as an assertion failure located in the check from the runner's structured report, a module the card names and the tree lacks stubbed by the app first; then what the checks are worth, measured and never decided by the app (pass 4): the static gate's notes, the wrong implementations of the app's they pass, the mutants of the builder's code they let live, kept for the review; and a contestation only as a proof the app runs (pass 5): the objection seat writes a rival implementation and one input, proved only if every check passes on the rival and it answers otherwise than the builder's code on an input in the card's domain; then one answer round (pass 6), held by the app's store, written before the author is asked (pass 9): the author, told the input and both results but not which is the builder's, answers with a value (what the input must return, an exception the card's text names, or that the card does not decide it), never code, the app writes the round check from it (one call, one assertion), runs it on the rival and on the builder's code first, the rival only showing that it pins something (pass 8: green on both, or not run on one side, it is refused with its cause), and then adopts it and runs it on the builder's code, green closing the hole and a red by its assertion sending the card back, any other red refused, with no label and a rival after the round counted only (pass 10: a value JSON does not keep or say decides nothing, and a round is consumed only by an answer, retried once at most); a rival with the same result opens that one round too (pass 7), the author told the input alone; one red on the rival, out of the domain, unreadable, or cut at its tokens or empty is set aside and counted; the seat on Carpe Diem's /v1, a refused model said with its cause and no other asked; never a question to the person), kept in the app's store with prints re-read before every run, run by the app in a jail of their own (no network) over an export of the capture with its own command line (Node's runner; pytest importing the export's tree and its src/, never the interpreter's packages; Cargo through rustup with the person's registry lent read-only; vitest and jest from the project's node_modules, which the builder's jail cannot write and whose print is compared at the control), reports read from the run's output, never from a file it can write, the exit code deciding, a diff touching a check, the harness or a dependency folder failing the task; integrity held by structure for pytest and node:test (the project's code in a process and a jail of its own, each pipe written by one side alone, the runner blind to the project's tree, the project's errors always classes the runner's side makes, a report its exit contradicts read as neither), a green elsewhere (Cargo, vitest, jest) "green, not verifiable", the red reliable; the report a third source of the verdict bound to the latest batch and the folder as it stands, that only takes passes away. Measured for real under the jail: the forges of both audits (never a green), the 58 honest checks (pass 4's usage), the audits' 59 falsified checks with the seats for real (pass 4's sufficiency). No session is bound in the app before C7.5 (the orchestrator), so nothing runs as a team yet. Open: C7.5 to C7.7 |
| Visible task list | yes | yes | yes | hidden | C2.1 |
| Plan and build modes | yes | yes | partial | todo | C2.5 |
| Long objective (`/goal`) | yes | no | no | done | ADR-0016 |
| Steer during the turn, queue | yes | yes | partial | done | ADR-0016 |
| Doom loop detection | partial | yes | no | done | C1.6, ADR-0124 |
| The project's tests and lint, rerun on request and confirmed once per folder | no | no | no | partial | C1.5, ADR-0125 (run_checks: detected, confirmed by fingerprint, run in the jail; not shown in the Code surface before C2.1, not measured on the bench) |

## Editing code

| Capability | Claude Code | opencode | Codex CLI | Status | Where |
|---|---|---|---|---|---|
| Tolerant replacement | yes | yes | yes | hidden | C0.1, C2.1 |
| Edit format chosen per model family | no | yes | yes | partial | C1.4 |
| Formatter after an edit | partial | yes | no | partial | C1.3, ADR-0125 (runs after an edit, untouched files left as written, project formatters confirmed first; not shown to the person before C2.1, not measured on the bench) |
| Language server diagnostics after an edit | partial | yes | no | partial | C2.1, ADR-0125 |
| An edit that does not parse is refused | no | no | no | done | C1.3, ADR-0125 (addendum: tree-sitter veto at `pre_tool_call`) |
| Structural search and rewrite | no | no | no | done | C1.5, ADR-0125 (addendum: `subrosa_code` MCP server) |

## Review and rewind

| Capability | Claude Code | opencode | Codex CLI | Status | Where |
|---|---|---|---|---|---|
| Diff in the conversation | yes | yes | yes | todo | C2.1 |
| Keep or revert a file | partial | no | no | done | ADR-0090 |
| Keep or revert a hunk | partial | no | no | todo | C2.2 |
| Checkpoints per step and rewind | yes | yes | no | partial | ADR-0124 (steps and rewind recorded; the rail is C2.3; until then no interface shows a rewind's `backgroundAlive` or its `keptUncertain`) |
| Undo what the shell wrote | no | yes | no | done | ADR-0124 (every write in the folder is recorded or named: a file or folder the snapshot cannot read is named, its step uncertain, and a rewind says it left it as it is, tested down to a folder in `0o600` beside an unreadable decoy; writes under `.git` are neither observed nor undone; on Windows and Linux git runs without the Seatbelt profile; a `.git` folder that is no repository of the person's is named, never read, and never removed by a rewind (the boundary of gate P1, which holds for working files): the step is uncertain and the person removes it in one gesture, archived first (`subrosa-code timeline discard-git`, any spelling git takes for `.git`, a second confirmation when it may predate the run, removed through one descriptor and reported as it went, journaled so a stop is settled at the next opening, and never left out of the walk past the gesture; a record of it that cannot be read never stops a rewind, makes the steps partial, and is set aside with `subrosa-code timeline set-aside-discard`); a call's change in a repository of the person's whose branch or commit moved during it is undone and named, kept with `--keep-moved-repos`; rewind through the CLI today, the app's rail comes with C2.3, and with it the panel that shows a step's `uncertain_because`, the snapshot's `left_out` and a step with no file) |

## Safety

| Capability | Claude Code | opencode | Codex CLI | Status | Where |
|---|---|---|---|---|---|
| Rules by pattern (command, path) | yes | yes | yes | partial | C3.1, ADR-0126 (allow, ask, deny by tool and pattern; a shell line judged command by command by tree-sitter, the strictest answer kept, what no rule can read always asked; paths out of the project named; "always" proposes the arity prefix and keeps the rule as edited on the card; rules carry `match`/`not_match`; an allow decides only a command understood in full (argument schemas, addendum of the same date); gate: 0 false allow on 300 commands and 0 of 84 evasions, 3.0 % needless asks under the jail (globs named on disk, `echo` as text, `sed -i` where BSD and GNU agree); third addendum after an independent audit: a positive grammar of the tree, one reader of options with roles, `.git` at any depth and case, strict sed and awk readers, "this session" kept by the app, a differential oracle with the real bash 3.2 (3,240 lines, 0 divergence), gate 0 false allow on 300 + 100 bash-semantics commands, 3.2 % needless asks under the jail; fourth addendum after the re-audit: naming git's repository asks and `safe.bareRepository=explicit` is forced in the runtime's environment, "this session" bound to its card and to the reasons shown, the terminal's environment failing closed, an oracle that reads the sandbox's refusals from the unified log and forces both branches (3,240 lines, 0 divergence, 0 refusal); fifth addendum after the third audit: a hard link's source is written and a write to a file with another name on disk asks, `core.fsmonitor=false` forced in depth, the oracle runs every path of a line (one issue per program), gate 0 false allow on 300 + 144, 2.6 % needless asks; sixth addendum after the fourth audit: a link's kind read by the one reader of options, a copy into a folder judged on the files it replaces, the oracle's loops, partial coverage and per-run state, gate 0 false allow on 300 + 152; seventh addendum after the fifth audit (8/10, gate met): the folders on a copy's way, `$'\ '` asked, the oracle failing on partial coverage and run under bash 3.2 and bash 5.3 (0 divergence); eighth addendum after the sixth audit: `.*` judged with `.` and `..` as bash 3.2 gives them (the union of both bashes), the oracle's generator carrying every known bash 3.2/5 difference, loops changing their issue up to the fifth call, a fast oracle (about 300 lines under every bash on the machine) in every `cargo test` and the full one run by hand and weekly on Linux under bubblewrap, gate 0 false allow on 300 + 157; ninth addendum after the seventh audit (9/10): on Linux every folder of programs covered by tripwires but for bash and the oracle's wrappers, bash exiting 126 or 127 a divergence, the lane's first run left for after the merge; tenth addendum after the eighth audit (9.5/10): nothing writable under the jail but the world, the jail's limits (library folders, the loader, `/proc/*/exe`) written with why they hold, a witness mode for the lane's first run. Open: listing and removing kept rules waits for C2.x; the project's file is read once the project is trusted (C3.2, addendum "project trust"); **the most serious remaining risk is C2.5**: under the jail an allowed program (`python3 x.py`, `make`, a test) can write `.git/hooks` or `.git/config`, and a hook so planted runs at the next `git status` or `git commit`, until C2.5 makes `.git` read-only in Sandboxed; Git Bash on Windows is judged from documentation, not run) |
| Auto mode with a classifier | yes | no | yes | todo | C8.1 |
| File sandbox | yes | no | yes | partial | C2.5, C4.1, C4.1b (every build's data folder, the notes' database among it, neither read nor written from any jail but for what the runtime runs from; a Code mode runtime opens its own home alone, never the other conversations, and what comes back from it is admitted against the app's own record of what it gave (third pass); the notes' server runs outside the jail under a narrower profile, reached through the app's loopback, its read tools alone for Code mode) |
| Network sandbox (host list) | yes | no | yes | partial | C4.1, ADR-0127 (a proxy per run on the loopback, the run's list with the refusal first, names judged on the addresses the proxy resolved, a tunnel's TLS name checked, the kernel refusing everything but the run's loopback ports and the resolver; a ledger complete by construction (a decision row before each connection opens, a closing row, nothing lost silently, an unwritable ledger refusing everything); "Allow for this run" on the card; this machine's own networks refused whatever their range. It filters by name and address, and does not guarantee the final site behind a shared front (no TLS interception). Covered: the code CLI and the commands of its folder, and since C4.1b a chat in Code mode, which runs in a runtime of its own, in a home of its own, under its run's proxy and its own completion proxy (a closed list of fields: no provider-side search, page read or tool), two at once at most, never falling back to the shared runtime; the chats without Code mode keep the shared runtime, unfiltered, said on the card; the runtime's own `openrouter.ai`, `pypi.org` and scanner download are cut without a patch (its update check cache, `model.context_length`, `TIRITH_ENABLED=0`): 0 undeclared host on the offline bench, a paid pass remains) |
| Credential masking | yes | no | no | partial | C4.1, ADR-0127 and its addendum (the run's environment is a closed list, so no credential enters unless the person declares it; a variable declared secret reaches the run as a stand-in, the real value never enters the jail; a stand-in in a plain request, in any spelling, is refused and recorded. Not done, on purpose: putting the real value back toward an approved host, which needs TLS interception; a command that needs the real credential cannot have it from the jail) |
| Secret files (`.env`, keys) | partial | yes | no | done | C3.5, ADR-0126 and ADR-0140 (addenda of 2026-11-09 and 2026-11-10, six passes: under the jail the kernel refuses every read, write, link, clone, rename and removal of the agent's secret files wherever the jail may write, the renaming of a credential folder, and the other names of a secret made before the run; an approved read goes through read_file, served by the app for a model in a TEE; without the jail the engine judges each command, a moved folder or a read it cannot resolve counting as a read of its secrets, said on the card; git's objects held by the engine; every model request names its session and its home, and the provider proxy refuses outside a TEE a marked conversation, what it received, its home's side requests (bounded: forgotten with the conversation or from Settings), and any request that carries a value the app served (each format's secret fields read as written, keyed prints, encoded and normalized forms, forgettable from Settings), from what it reads itself, failing closed; the runtime's memory and the search of past chats keep nothing from one; open: running a project's command with its `.env` (S4, next lot), a name not in the table, Settings for the rule waits for C2.x) |
| Trust granted to the project | yes | no | yes | partial | C3.2, ADR-0126 (addendum "project trust": what a folder brings that can run or steer the agent is listed without running anything, by the confined reader, and fingerprinted; the answer, trusted or read only, is kept by the app outside the folder, by folder and fingerprint, and asked again when the content changes; the project's rules file is read only through it, from the bytes hashed; gate: a trapped repository runs nothing before the answer, its rules count after, and a change asks again. Second addendum after an independent audit (3/10): the gate holds for what the runtime runs by itself (it starts outside the folder, given it by `TERMINAL_CWD`; its Python probe off; git disarmed by the environment and the language servers off until the trust; restarted when the trust changes), builds, tests and scripts ask until the trust, the inventory asks the disk for names and follows links inside the folder, reads above it (a parent's `.hermes.md`, the repository git uses), shows every allow, hides nothing; proved with the real runtime and a model that obeys `AGENTS.md`. Open: instruction files are shown marked "not approved" rather than withheld (the runtime reads them from the folder); the card sits in the session bar until the run bar of C2.x; the project's MCP servers have no executor yet; its hooks (C3.4) and commands (C3.3) run only through the trust) |
| Injection analysis on tool results | partial | no | no | hidden | C8.1 |

## Context

| Capability | Claude Code | opencode | Codex CLI | Status | Where |
|---|---|---|---|---|---|
| AGENTS.md and CLAUDE.md | yes | yes | yes | done | ADR-0014 |
| Compaction | yes | yes | yes | done | ADR-0006 |
| Large outputs kept out of context | yes | yes | yes | partial | C1.6, C2.4 |
| Repository map or index | no | no | no | todo | C8.3 |
| Memory across sessions | yes | no | partial | done | ADR-0009 |
| Other repositories as references | partial | yes | no | partial | C3.3, ADR-0126 (addendum of the same name: `references` of a trusted folder's `opencode.json`, a path or an `https` repository copied read-only into the app's cache, `@alias/file` passing `external_directory`. Open: no button to copy again or remove a copy) |

## Extensions

| Capability | Claude Code | opencode | Codex CLI | Status | Where |
|---|---|---|---|---|---|
| MCP with OAuth | yes | yes | yes | done | ADR-0092 |
| Skills (agentskills.io format) | yes | yes | yes | done | ADR-0006 |
| Project commands in files | yes | yes | yes | partial | C3.3, ADR-0126 (addendum of the same name: `commands/*.md` of `.claude/`, `.agents/`, `.opencode/` in the slash menu of a trusted folder; `$ARGUMENTS`, `$1`, typed parameters with a form, `@file` through the rules, `!`cmd`` run in the jail at the turn's start only while trusted as it was. Open: a command's `model` is not applied) |
| User-defined hooks | yes | yes | partial | partial | C3.4, ADR-0126 (addendum "the project's hooks": `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse` and `Stop` read in `.claude/settings.json` and `.claude/settings.local.json` only once the folder is trusted as it is now, run by the app in the runtime's jail as runs of their own (`spawn_in_run`, output bounded as it is read, the run ended by the reaper at its end or deadline), judged by the app; `PreToolUse` only tightens the other gates, combined in one answer; every failure refuses; the scripts a hook names are in the fingerprint (second pass). Open: the format's other events and its `prompt` hooks; a hook's `updatedInput` is refused, not applied) |
| Agents defined in files | yes | yes | yes | partial | C3.3, ADR-0126 (addendum of the same name: `agents/*.md` as delegation profiles of a trusted folder, their `tools` enforced. Open: their `model`, as for subagents) |

## Surfaces

| Capability | Claude Code | opencode | Codex CLI | Status | Where |
|---|---|---|---|---|---|
| Integrated terminal | yes | yes | yes | todo | C2.4 |
| Reading code with highlighting | partial | partial | partial | partial | C2.6 |
| Git interface | partial | no | no | todo | C5.1 |
| Desktop application | yes | yes | yes | done | ADR-0090 |
| Following the work from the phone | yes | partial | partial | partial | C6.3 (C6.1 shipped, ADR-0130: each run's state and step digest reach the phone as a sealed mirror, woken by the long wait, no relay and no socket; C6.2 shipped, ADR-0130 addendum of 2026-11-17: an approval of a run of the app is answered from the phone, bound to the run, the call, the hash of its arguments, a nonce and an expiry, signed by a Secure Enclave key behind Face ID enrolled through the vault, checked against the desk's own record, round trip p95 under 2 s on the bench; open: the screens (C6.3), runs of the CLI and of external engines (C6.4)) |
| Headless mode (CI, scripts) | yes | yes | yes | todo | C0.2 |
| Agent Client Protocol | partial | yes | partial | hidden | C4.4, C4.5, C8.7 (C4.3 shipped the ACP client in the code CLI: `--engine claude-code` drives Claude Code under the jail and through the passthrough, ADR-0128 addendum of 2026-11-16; the app's engine choice is C4.5, opencode C4.4) |
| GitHub (PR, review, action) | yes | yes | yes | partial | C5.2 |
| Parallel work in worktrees | yes | partial | partial | todo | C5.3 |

## Models and cost

| Capability | Claude Code | opencode | Codex CLI | Status | Where |
|---|---|---|---|---|---|
| Frontier coding models | partial | yes | partial | done | ADR-0090 |
| Confidential inference (TEE) | no | no | no | done | ADR-0017 |
| Budget ceiling per run | no | no | no | partial | C1.6, C2.5, C4.2 (ADR-0128: an external engine's calls are counted against the run budget in Rust, each request's ceiling reserved before it is relayed and an answer cut during a stream; how closely the count follows Carpe Diem's ledger is the P4 gate, measured with C4.3; the run bar's setting is C2.5) |
| Measured pass rate on a benchmark | no | no | no | todo | C0.1 |
