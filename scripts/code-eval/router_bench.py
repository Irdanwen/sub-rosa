# /// script
# requires-python = ">=3.12"
# ///
"""The router's gate (lot C8.6, ADR-0149): the cost of a resolved task, with
and without the router, read against `router-gate.json`.

    python3 scripts/code-eval/router_bench.py plan
    python3 scripts/code-eval/router_bench.py score BASELINE.jsonl ROUTER.jsonl

`plan` spends nothing: it prints the two `run.py` commands the gate asks for
and the most they may cost. It never runs them: THEY SPEND MONEY on the Carpe
Diem key, and wait for the recharge. `score` reads two results files and
exits 0 (the gate holds), 1 (it does not) or 2 (the measure is invalid: too
few paired tasks, nothing resolved, a bench error).
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from codeeval import results  # noqa: E402

GATE_FILE = Path(__file__).resolve().parent / "router-gate.json"


def load_gate(path: Path = GATE_FILE) -> dict:
    return json.loads(path.read_text())


def attempts(records: list[dict]) -> dict[tuple[str, int], dict]:
    """The scored attempts by (task, pass); a bench error is not one."""
    return {
        (r["task"], r["pass"]): r
        for r in records
        if not r.get("bench_error") and r.get("resolved") is not None
    }


def score(baseline: list[dict], router: list[dict], gate: dict) -> dict:
    rules = gate["gate"]
    a, b = attempts(baseline), attempts(router)
    paired = sorted(set(a) & set(b))
    verdict: dict = {"paired": len(paired), "valid": True, "holds": False, "reasons": []}
    if len(paired) < rules["paired_tasks_min"]:
        verdict["valid"] = False
        verdict["reasons"].append(f"only {len(paired)} paired tasks, {rules['paired_tasks_min']} needed")
    base = [a[k] for k in paired]
    rout = [b[k] for k in paired]
    base_resolved = sum(1 for r in base if r["resolved"])
    rout_resolved = sum(1 for r in rout if r["resolved"])
    if base_resolved < rules["baseline_resolved_min"]:
        verdict["valid"] = False
        verdict["reasons"].append(f"the baseline resolved {base_resolved}, {rules['baseline_resolved_min']} needed")
    if rout_resolved == 0:
        verdict["valid"] = False
        verdict["reasons"].append("the router arm resolved nothing: no cost per resolved task")
    if any(r.get("cost_usd") is None for r in base + rout):
        verdict["valid"] = False
        verdict["reasons"].append("an attempt has no cost: the run budget could not be read")
    n = max(len(paired), 1)
    verdict["pass_at_1"] = {"baseline": 100 * base_resolved / n, "router": 100 * rout_resolved / n}
    verdict["drop_points"] = verdict["pass_at_1"]["baseline"] - verdict["pass_at_1"]["router"]
    if not verdict["valid"]:
        return verdict
    cost = lambda rs: sum(r["cost_usd"] for r in rs)  # noqa: E731
    per_base = cost(base) / base_resolved
    per_rout = cost(rout) / rout_resolved
    verdict["cost_per_resolved"] = {"baseline": per_base, "router": per_rout}
    verdict["reduction"] = 1 - per_rout / per_base if per_base > 0 else None
    if verdict["reduction"] is None:
        verdict["valid"] = False
        verdict["reasons"].append("the baseline cost nothing")
        return verdict
    if verdict["reduction"] < rules["cost_per_resolved_reduction_min"]:
        verdict["reasons"].append(
            f"cost per resolved task fell {100 * verdict['reduction']:.1f} %, "
            f"{100 * rules['cost_per_resolved_reduction_min']:.0f} % needed"
        )
    if verdict["drop_points"] > rules["pass_at_1_drop_max_points"]:
        verdict["reasons"].append(
            f"pass@1 fell {verdict['drop_points']:.1f} points, at most {rules['pass_at_1_drop_max_points']} allowed"
        )
    verdict["holds"] = not verdict["reasons"]
    return verdict


def plan(gate: dict) -> list[list[str]]:
    spend = gate["spend"]
    commands = []
    for name, arm in gate["arms"].items():
        commands.append(
            [
                "uv", "run", "scripts/code-eval/run.py",
                "--suite", gate["suite"], "--engine", arm["engine"], "--model", arm["model"],
                "--passes", str(gate["passes"]),
                "--budget-per-task", str(spend["budget_per_task_usd"]),
                "--max-total-usd", str(spend["max_total_usd_per_arm"]),
                "--out", f"scripts/code-eval/results/router-gate-{name}.jsonl",
            ]
        )
    return commands


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("plan")
    scoring = sub.add_parser("score")
    scoring.add_argument("baseline", type=Path)
    scoring.add_argument("router", type=Path)
    scoring.add_argument("--gate", type=Path, default=GATE_FILE)
    args = parser.parse_args(argv)
    if args.command == "plan":
        gate = load_gate()
        ceiling = 2 * gate["spend"]["max_total_usd_per_arm"]
        for command in plan(gate):
            print(" ".join(command))
        print(f"most the two arms may spend: ${ceiling:.2f} (not run: waits for the recharge)")
        return 0
    verdict = score(results.read(args.baseline), results.read(args.router), load_gate(args.gate))
    print(json.dumps(verdict, indent=2))
    if not verdict["valid"]:
        return 2
    return 0 if verdict["holds"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
