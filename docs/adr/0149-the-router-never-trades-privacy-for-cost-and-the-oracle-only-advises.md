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
