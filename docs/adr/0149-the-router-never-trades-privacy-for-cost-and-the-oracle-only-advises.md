---
status: accepted
date: 2026-11-29
---

# ADR-0149: The router never trades privacy for cost, and the oracle only advises

Lot C8.6 of the Code plan (idea 6, "the cost and privacy router", and the
`ask_oracle` tool). Builds on
[ADR-0141](0141-the-auto-mode-judge-answers-only-what-the-rules-leave-to-the-person.md)
(trust labels, the rule that a model the operator refuses is said and
replaced by none), [ADR-0128](0128-an-external-engine-reaches-carpe-diem-through-a-metered-passthrough.md)
(a ceiling reserved before a request), ADR-0034 (a verdict never runs on the
author's weights) and C3.5 (secrets go to a TEE only). No migration: number
094 stays unused.

## Context

A run on one model pays the dearest price for every step: reading files,
planning, editing. The plan asks for the model to be chosen step by step
(a fast one to explore, a strong one to plan and debug, a code model to edit)
and a tool by which the agent asks a stronger model when it is stuck, with a
gate: 30 % less cost per resolved task, pass@1 within 2 points. The danger is
the obvious one: a router that optimises cost will, sooner or later, send a
secret or a private codebase to a cheaper, less confidential market.

## Decision

1. **Privacy is a floor, never a criterion.** `code::router::route` keeps a
   candidate only if its privacy (`tee` above `private` above `anonymized`,
   from the catalog's own `privacy` and TEE-attestation capability, the
   reading C3.5 uses) is at least the run's own model's, and a TEE when the
   request carries a secret (a value the app served, a mark of a secret read
   in the run's sessions, or a body that cannot be checked). A run model the
   catalog does not list leaves the floor at a TEE: nothing known, nothing
   lower. Consequence, accepted: Opus 5.5 (anonymized) is the plan's oracle
   only for a run that already uses an anonymized model; a run on a private
   model asks a private frontier model (Kimi K3). A person's explicit consent
   to a lower floor would be a new decision, not a setting added here.
2. **The rules are written, and say what they are.** `src/lib/code/router-rules.json`
   lists, per step (`explore`, `plan`, `debug`, `edit`, `verdict`), the
   candidates in order. `measured: false` until the bench has run: starting
   values, and the router is **not applied to a live run by itself**. The
   code decides nothing the table does not list.
3. **No silent fallback.** The first listed candidate that is served, above
   the floor, able to call tools when the step does, priced, within the
   budget left and, for a verdict, not of the author's family, wins. Each one
   passed over is in the `Decision` with its cause; when none remains the
   answer is a `Refusal` naming every cause. A model the operator refuses
   at call time ends the call with its cause: no other is tried (the rule of
   C8.1).
4. **A verdict never takes the author's family** (ADR-0132), by
   `council::seats::model_family`, in the router; and the oracle gives no
   verdict: it advises on a plan or a bug only, and a test proves that
   `council`, `code::checks` and `code::auto` never reach the router.
5. **The oracle is a counsel, never a permission.** `ask_oracle` (the
   `subrosa_code` MCP server, route `/structure/oracle` behind the folder
   token) returns text the app labels `agent` (`trust-sources.json`):
   untrusted for Auto. The module names no approval, no writer of a rule and
   no run start (a test reads its source). The answer begins with a line the
   app writes: which model answered, what it cost, that it is advice.
6. **Cost is reserved before and counted after.** The call's ceiling (the
   request's bytes as tokens and the answer it may write, at the model's
   prices, with the operator's measured allowances) is held on the run's
   guard atomically (`RunGuard::try_reserve_side`, the C8.3 pattern, applied
   here as it is on its branch) before the request leaves; a run with no
   budget, or less left than the ceiling, gets no call; a question whose
   ceiling is over $0.25 is refused; a run has at most 12 questions. After
   the call the billed cost is counted (an app run in the guard, a CLI run in
   its process ledger, read back by the hold), a timeout at its ceiling, a
   refusal at nothing. The tool's description tells the agent the cost and the
   cap before it calls; the answer says what it cost.
7. **Which run: the caller's own call, never the folder.** A folder token
   names a folder, not a run, and a security review of the first commit found
   that resolving the run by folder could charge another run and read another
   run's secret marks. The caller is now named by its call: the plugin's
   `/guard/check` of the oracle's call (every tool call passes it, in Plan too)
   opens a single-use **window** (`router::window`) keyed by the spawn that
   reported it and the call, holding the run and the session lineage; the
   folder token carries the spawn its ticket was issued for
   (`structure::issue_ticket_for`), and the route takes the one open window
   of that spawn. No window, several windows (two questions at once), a token
   without a spawn: refused with a sentence, nothing asked, nothing charged,
   no window consumed when ambiguous. The secret floor reads the caller's
   lineage and the run's other sessions (a superset: stricter only), the
   served-value prints and the mark in the body, and fails closed to a TEE
   when it cannot read them. The MCP server cannot send the session id (it
   does not know it); the plugin's report is the equivalent, and the same
   one C8.3 uses for its wiki question.
8. **The gate is measured by a paid bench, written first.**
   `scripts/code-eval/router-gate.json` (committed before any paid run) and
   `router_bench.py` read two results files of the gate20 suite: cost per
   resolved task at least 30 % lower and pass@1 at most 2 points lower
   (with 20 tasks, no task fewer), or the measure is invalid, never passed.

## Observed on 2026-11-29

A one-token probe per listed model ($0.0058 in all): `claude-opus-5-5`,
`kimi-k3`, `kimi-k2-7-code`, `zai-org-glm-5-2`, `deepseek-v4-flash`,
`e2ee-kimi-k3-1-pro-p`, `e2ee-glm-5-3-p`, `e2ee-glm-5-3-flash`,
`e2ee-deepseek-v4-1-flash-1017` and `e2ee-qwen3-6-35b-a3b` are served.
`e2ee-kimi-k3-p`, `e2ee-glm-5-2-p` and `e2ee-gpt-oss-120b-p` answered `400
no longer available upstream`: the first draft of the rules named them, and
the live catalog would have shown them as not served; the table now lists
what the operator serves. "TEE" is the catalog's `supportsTeeAttestation`
(or privacy `e2ee`), the reading of C3.5 (`listed_in_tee`): Opus 5.5, Kimi K3
and Kimi K2.7 Code do not have it, the `e2ee-` models do.

## Not done here

The paid bench has not run (the balance waits for a recharge); the router is
not applied to a live Hermes session (switching the model per step is a
separate seam, after the gate); no window shows the router's decision beyond
the oracle's answer line; the CLI's `subrosa-code` has the tool but no flag
to turn it off for the bench's solo arm.

## Consequences

The oracle can cost the person money without their click: bounded by the run's
budget they set, by $0.25 a question, 12 a run, and said in the answer. The
guard gained the reserve of C8.3 (identical text, so the two branches merge
cleanly).

## Addendum 2026-11-30: the window is the call's own, the cost is counted at the worst, Plan may ask (second pass)

An independent audit (4 medium defects, D1 to D4, and a fifth, D5) found what
the first pass left open. Decisions, none of which reopens the privacy floor:

1. **The window is the print of one call (D1, D5).** `/guard/check` of the
   oracle's call opens a window holding the session, the tool call's id and
   the SHA-256 of the exact question (`context`, `kind`, `question`, written
   as compact JSON with sorted keys; the plugin's `oracle_print` and
   `window::fingerprint` write the same bytes, a test holds them equal). The
   key is (spawn, session, call id), so two runs of one runtime that carry the
   same provider-made id are two windows. The tools' route consumes only the
   window whose print is the question it receives: no other window serves,
   even of the same runtime. A question that matches none is refused ("not the
   one the call began with") and frees nothing. A window dies with its call:
   the plugin reports the end of the call (`post_tool_call`, any outcome,
   `/guard/end`), a spawn's end closes what is left (`close_spawn`, called
   where the run's spawn is forgotten, and `close_run`), the ten minutes
   remain the last resort. Two windows carrying one question are closed
   together when it arrives, so the retry "one at a time" is served at once;
   two parallel calls with different questions are each served for themselves.
2. **The cost is counted at the worst when it is not sure (D2).** The count is
   the maximum of the operator's header and an estimate: the answer's real
   tokens at the table's price times 1.25 (`ESTIMATE_FACTOR`, fixed by a
   test: the operator may add its own margin). A header that is absent, zero,
   negative or unreadable is no price; a field of the usage the operator left
   out counts at its most; with no usage and no header the whole hold is
   counted. The rule of C8.9: a refused connection (nothing left) counts
   nothing, a line cut or silent after the request was sent counts the whole
   hold and the sentence says "the operator may have billed this question".
3. **Plan may ask the oracle (D3).** It writes nothing and spends from the
   run's own budget, under the same floor and hold. `ask_oracle` is in the
   closed list of Plan's tools (`PLAN_READ_ONLY_TOOLS`), and Plan's refusal
   sentence and the tool's description say so. A run held by a phone
   instruction does not get it (`reads_only` excludes it): that hold changes
   nothing and spends nothing until the person answers.
4. **The bench has no way out (D4).** `router_bench.py score` takes the first
   and only attempt of each of the 20 tasks (a second record is a refused
   re-run), refuses a cost of zero or absent, another model, engine, suite or
   task, scores a bench error as a failed attempt of its arm (never a pair
   left out; its cost is its own, else its arm's dearest), and refuses a
   rubric whose hash is not the committed one (`router-gate.json` version 2,
   thresholds unchanged). The rubric now says what the router arm measures:
   the code model, the oracle and the agent's choice to ask TOGETHER, and not
   the router, which no session applies.
5. **`measured` is read.** `route()` refuses while the rules are starting
   values; only the oracle, which chooses its own consulting model and holds
   the same floor, goes without (`consult`). The twelve questions are counted
   in the run's row (`code_runs.oracle_questions`, migration 094), so a
   restart gives none back; a process with no database counts in memory. A
   model the catalog lists twice has the stricter floor as the run's own
   author and the lower privacy as a candidate. A served value is carried by
   a test through the real store (`secret_values::remember`).

What this does not do: the real path (Hermes, plugin, MCP, a real run) is
still unproved by any test of ours, and Hermes may hand the plugin arguments
that differ from the MCP's (a refusal, never a wrong charge). The paid bench
still waits for the recharge.

## Addendum 2026-11-30: the finish (third pass)

The confirmation of the second pass (9.3 out of 10, no medium or high defect)
left three low ones and a few limits. Decisions:

1. **One way to know a run (B1).** `runs::adopt` installs what the process
   must know of a run: its author (the model a verdict must differ from) and
   the database its oracle questions are counted in. It is called from
   `runs::create` and from `commands::followed_row`, which `ensure_live` reads
   the row through, so a run found live after a restart is as known as one
   just created, and its twelve questions and its author are not lost. There
   is no second copy of the installation.
2. **A true header is counted as it is (B2).** A readable, positive header at
   least the tokens' price (to a micro-dollar) is the operator's own bill and
   is counted without margin; the margin of 1.25 applies only when the header
   is missing, unreadable, zero, or under the tokens' price. The factor is
   still fixed by a test, and the figure the agent reads is the figure
   counted.
3. **A bench failure does not spoil the bench (B3).** `run.py` retries a task
   whose run broke on the bench's side ONCE, and writes the retry IN PLACE of
   the broken record (`resumed: 1`, the error it replaces, and what that
   attempt cost, which `score` adds). Only a bench error is ever replaced: a
   task that resolved or failed is never run again, and a second failure is
   final. `score` accepts that one form and refuses any other mark of a second
   attempt. `gate20` is pinned by a hash in the rubric (`suite_sha256`: each
   task's id and suite, in order), so the rubric is version 3, written before
   any paid run; the thresholds are unchanged. The pin covers which tasks, not
   the content of their files.
4. **The app run without a budget (point 4).** The sentence of the refusal now
   says why and where to set a budget (the run bar, "Run budget in dollars"),
   in the six languages. A fact the audit did not have: `start_app_run`
   creates the row without a budget, but the guard `attach` registers
   (`guard_of_row`) gives such a run the default budget of $2 until the
   person sets another. So an app run always has a ceiling and the oracle is
   served against it; the refusal appears only for a run no guard follows. A
   test builds the row exactly as `start_app_run` does and asks through that
   guard.
5. **A connect timeout sent nothing.** A connection that ran out of time
   connecting counts nothing (the rule of C8.9); only a line that connected
   and then went quiet or was cut counts the whole hold. `failure_of` reads
   `is_connect` alone.

Limits written, not corrected, because a structure would not correct them:

- **A secret cut between the question and the context, or reversed,** is not
  a value the detector holds, so the question may go to a model that is not a
  TEE. It is a detector of values, not of fragments; the privacy floor of the
  run's own model still holds.
- **The residue of D1.** If the plugin's check of run B is lost while run A's
  window carries the same words, A's window serves B's identical question and
  A is charged. It needs identical words and a lost check; the window carries
  no session identity the tools' route could compare, because the route is
  behind a folder token. Accepted: the cost is bounded by A's own budget.
- **A positive header under the tokens' price is ignored** (the maximum
  counts): conservative by construction.
- **The bench's records are not signed.** `resumed` and the costs are
  written by `run.py` and read by `score` on trust in the journal.

## Addendum 2026-11-30: the end of lot C8.6 and the paid bench

**Three low defects closed.** The header tolerance is one micro-dollar
(`1e-6`, the unit of the operator's integer header), fixed by a test with a
figure the operator rounded down, so a true header is counted as it is
(mutant M11, which survived, is killed). The oracle's client has its own
connect timeout (10 s, `ORACLE_CONNECT_TIMEOUT`), shorter than the 80 s of the
whole call, so a connection that is never made ends as a connect error and
counts nothing whatever the system's own limit is; a test goes through the
product's client (`oracle_client()`). `attach` hands the row it read to
`register_from_row`, which a test runs for real (a row with a budget of $0.75
registers a guard of $0.75); the mutant that ignores the row (M13) is killed.
What stays outside a test is the line of `attach` that reads the row from the
database, which needs an `AppHandle`.

**The bench, run once, is invalid.** Rubric version 3, `gate20`, one pass,
$0.50 a task and $6 an arm, on a binary built from `78ad5f0a2`. Result
(`router_bench.py score`, exit 2): the baseline (`kimi-k3`) scored 16 of the 20
tasks, because its cost ($0.41 a task on average, $5.706 for 16) used the
$6 cap before the last four tasks could start (a task starts only if its
whole $0.50 is left). The rubric requires 20 attempts, so the measure is
invalid, not failed and not passed. The router arm (`kimi-k2-7-code`) scored
all 20: 9 resolved, $1.838. Read only for what it is, over the 16 tasks both
arms have: 8 resolved each, $5.706 against $1.635. That is not the gate, and
is not to be read as one.

Two facts the bench shows regardless of the verdict. The `expected_total_usd`
of the rubric ("about 8 to 12") was too low for the baseline, whose model
costs about $0.41 a task here: with the thresholds untouched, a new version of
the rubric (version 4, dated, written before the run that uses it) must
raise `max_total_usd_per_arm` for the baseline (about $9 would hold 20 tasks)
or the baseline must be rerun on a cheaper model; the 16 baseline records and
the 20 router records are first attempts of the same tasks under the same
thresholds, and are kept in `scripts/code-eval/results/router-gate-*.jsonl`.
And the router arm never asked the oracle (no `ask_oracle` call in 20 runs,
no stronger model in the ledger): it measured `kimi-k2-7-code` alone, as the
rubric says it measures three things together, not one of them separately.

**`measured` stays `false`.** The gate was not passed, so the routing rules
stay an experiment applied to no live session (the plan's rule for P8).

## Addendum 2026-11-30: why the router arm never asked the oracle (investigation, $0)

The bench above said "no `ask_oracle` call in 20 runs". It was replayed for
real, at no cost: the shipped `subrosa-code` binary, a task of `gate20` launched
by `run.py`'s own `run_command` (build mode, `--approvals checks`,
`--trust-folder`), against a local fake operator that keeps every request body
and serves the operator's real public catalog and price table.

- **The tool reaches the model.** `mcp__subrosa_code__ask_oracle` is in the
  `tools` list of every request the model gets (27 tools, in each of the 4 to 5
  requests of a run). Nothing in the bench's layout removes it: the bench has
  no flag that does (the "no flag to turn it off for the solo arm" of this ADR
  is why the baseline had the tool as well).
- **Nobody tells the model when to ask.** The system prompt never mentions the
  oracle. The only words are the tool's description ("use it rarely, for a plan
  before a large change or a bug you have already tried to fix"). The router
  escalates nothing: `route` is called by nothing (decision 2, "not applied to
  a live run"), and `consult` only by the oracle itself. No rule, no failure
  count and no loop detector sends a run to the oracle. That is the design this
  ADR wrote (the agent decides), not an unwired path, and it is left to a new
  decision.
- **A defect, fixed: the oracle could not have answered anyway.**
  `Candidate::from_dto` read the sidecar's model table (credits, 1 credit =
  $0.001, `june-api`'s `CREDITS_PER_USD`) at a hundredth of a credit, ten times
  the real price. With the operator's real table a Kimi K3 consultation was
  estimated at $1.03 (30 000 + 4 000 tokens) against a $0.50 task, so
  `consult` passed over every model ("more than the budget left", Opus being
  below the floor of a private run): `ask_oracle` was refused on every call of
  the bench. Every test handed the router candidates already in dollars, so none
  went through `from_dto`, the function the binary calls (the lesson of C8.5).
  The conversion now divides by `CREDITS_PER_USD` (1 000), pinned to the
  sidecar's constant by a test; new tests build the catalog through `from_dto`
  from the published credits and ask the oracle on a $0.50 run.
- **The loop stops are real repetitions of the same call.** 6 of the 20 router
  runs (none of the 16 baseline runs; two of them were warned) were stopped by the identical-calls rule
  (3rd refused, 5th stops: one threshold, the product's). In 3 the model asked
  `read_file` of the same path with no `offset` five times (after the runtime's
  own "file unchanged" stub), while its text said it would read from another
  offset; in the other 3 it sent `patch` without `old_string` and `new_string` five times.
  Only `kimi-k2-7-code` did either. Whether the model or something before the
  guard drops those fields was not settled (a patch streamed in small fragments
  reaches the runtime whole).

## Addendum 2026-12-03: every model the app chooses alone is still served

The operator stopped serving `kimi-k2-7-code` (the router's edit and verdict
rules) and `nvidia-nemotron-3-nano-30b-a3b` (the dictation cleanup). A
recount of every id the app picks without the person (catalog read free, no
key) found these two, three Studio ids in the known list, and six test cases.

- **The router's replacement keeps the privacy tier.** `kimi-k2-7-code` becomes
  `kimi-k2-6`: private like the model it replaces, $0.41 and $1.93 per million
  tokens. A replacement never trades privacy for cost, which is this ADR's rule.
  A test (`every_model_the_rules_name_is_in_the_frozen_served_list`) keeps every
  rule's model inside `scripts/served-models.json`.
- **A choice made by the app alone is an ordered list, never one id.** The
  dictation cleanup reads a private, standard-tier list against the catalog the
  sidecar serves and passes over a copy served with a lesser privacy. When
  nothing on the list is served the operator refuses by naming the model: a
  clear error, never a silent switch to another model.
- **The guard is `scripts/served_models_check.py`** (network, no key;
  `--offline` checks the frozen list against the code). It is not a CI test.

## Addendum 2026-12-03: migration 094 is used

The header above says "No migration: number 094 stays unused". That sentence is wrong: the oracle's limit of twelve questions is counted in `code_runs.oracle_questions`, added by `094_code_oracle_questions.sql`, and `run_migrations` replays it. Number 094 is therefore used, as `docs/index.md` now says. The decision itself is unchanged.
