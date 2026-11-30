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
exits 0 (the gate holds), 1 (it does not) or 2 (the measure is invalid: a task
missing, a second attempt of one, a cost of zero or absent, another model or
suite, nothing resolved, or a rubric that is not the committed one). The first
attempt of each task is the attempt, and a bench error is a failed attempt.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from codeeval import results, tasks  # noqa: E402

GATE_FILE = Path(__file__).resolve().parent / "router-gate.json"
# The rubric as committed (version 2, 2026-11-30): the SHA-256 of the file.
# A rubric of another hash is refused, so a result is never read against a
# bar written after it. A new version of the rubric is a new hash here.
GATE_SHA256 = "82c1866c8e30ea35a5b1d4a59b25ee25258a7d6c41c7364c612badf1e3c3706c"


class InvalidMeasure(ValueError):
    """The records cannot be scored: the measure is invalid, never passed."""


def load_gate(path: Path = GATE_FILE) -> dict:
    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != GATE_SHA256:
        raise InvalidMeasure(f"{path} is not the rubric committed with this script (hash differs)")
    return json.loads(raw)


def arm_attempts(records: list[dict], arm: dict, gate: dict, name: str) -> dict[str, dict]:
    """The one attempt of each task of the rubric, or why there is none.

    The first attempt is the attempt: a second record for a task is a re-run
    and the journal is refused. A bench error is a failed attempt, not a
    pair left out."""
    expected = {task.id: task.suite for task in tasks.load(gate["suite"])}
    if len(expected) != gate["gate"]["tasks"]:
        raise InvalidMeasure(f"the rubric names {gate['gate']['tasks']} tasks, the suite has {len(expected)}")
    found: dict[str, dict] = {}
    for record in records:
        task = record.get("task")
        if task not in expected:
            raise InvalidMeasure(f"{name}: task {task!r} is not one of the rubric's {len(expected)}")
        if record.get("pass") != 1:
            raise InvalidMeasure(f"{name}: {task} has a record of pass {record.get('pass')!r}, only pass 1 is scored")
        if task in found:
            raise InvalidMeasure(f"{name}: {task} has two records: a re-run is not allowed, the first attempt counts")
        if record.get("model") != arm["model"] or record.get("engine") != arm["engine"]:
            raise InvalidMeasure(
                f"{name}: {task} ran on {record.get('engine')}/{record.get('model')}, "
                f"the rubric names {arm['engine']}/{arm['model']}"
            )
        if record.get("suite") != expected[task]:
            raise InvalidMeasure(f"{name}: {task} is of suite {record.get('suite')!r}, expected {expected[task]!r}")
        found[task] = record
    if len(found) != len(expected):
        missing = sorted(set(expected) - set(found))
        raise InvalidMeasure(f"{name}: {len(found)} of {len(expected)} tasks, missing {missing}")
    for task, record in found.items():
        cost = record.get("cost_usd")
        positive = isinstance(cost, (int, float)) and not isinstance(cost, bool) and math.isfinite(cost) and cost > 0
        if record.get("bench_error"):
            continue
        if not positive:
            raise InvalidMeasure(f"{name}: {task} has no cost above zero ({cost!r}): the run budget was not read")
        if not isinstance(record.get("resolved"), bool):
            raise InvalidMeasure(f"{name}: {task} says neither resolved nor failed")
    dearest = max(
        (r["cost_usd"] for r in found.values() if not r.get("bench_error")),
        default=None,
    )
    out = {}
    for task, record in found.items():
        if record.get("bench_error"):
            cost = record.get("cost_usd")
            positive = isinstance(cost, (int, float)) and not isinstance(cost, bool) and math.isfinite(cost) and cost > 0
            if not positive and dearest is None:
                raise InvalidMeasure(f"{name}: every attempt is a bench error")
            out[task] = {"resolved": False, "cost_usd": cost if positive else dearest}
        else:
            out[task] = {"resolved": record["resolved"], "cost_usd": record["cost_usd"]}
    return out


def score(baseline: list[dict], router: list[dict], gate: dict) -> dict:
    rules = gate["gate"]
    verdict: dict = {"valid": True, "holds": False, "reasons": []}
    try:
        a = arm_attempts(baseline, gate["arms"]["baseline"], gate, "baseline")
        b = arm_attempts(router, gate["arms"]["router"], gate, "router")
    except InvalidMeasure as error:
        verdict["valid"] = False
        verdict["reasons"].append(str(error))
        return verdict
    tasks_ids = sorted(a)
    verdict["paired"] = len(tasks_ids)
    base = [a[k] for k in tasks_ids]
    rout = [b[k] for k in tasks_ids]
    base_resolved = sum(1 for r in base if r["resolved"])
    rout_resolved = sum(1 for r in rout if r["resolved"])
    if base_resolved < rules["baseline_resolved_min"]:
        verdict["valid"] = False
        verdict["reasons"].append(f"the baseline resolved {base_resolved}, {rules['baseline_resolved_min']} needed")
    if rout_resolved == 0:
        verdict["valid"] = False
        verdict["reasons"].append("the router arm resolved nothing: no cost per resolved task")
    n = len(tasks_ids)
    verdict["pass_at_1"] = {"baseline": 100 * base_resolved / n, "router": 100 * rout_resolved / n}
    verdict["drop_points"] = verdict["pass_at_1"]["baseline"] - verdict["pass_at_1"]["router"]
    if not verdict["valid"]:
        return verdict
    cost = lambda rs: sum(r["cost_usd"] for r in rs)  # noqa: E731
    per_base = cost(base) / base_resolved
    per_rout = cost(rout) / rout_resolved
    verdict["cost_per_resolved"] = {"baseline": per_base, "router": per_rout}
    verdict["reduction"] = 1 - per_rout / per_base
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
    try:
        gate = load_gate(args.gate) if args.command == "score" else load_gate()
    except InvalidMeasure as error:
        print(json.dumps({"valid": False, "holds": False, "reasons": [str(error)]}, indent=2))
        return 2
    if args.command == "plan":
        ceiling = 2 * gate["spend"]["max_total_usd_per_arm"]
        for command in plan(gate):
            print(" ".join(command))
        print(f"most the two arms may spend: ${ceiling:.2f} (not run: waits for the recharge)")
        return 0
    verdict = score(results.read(args.baseline), results.read(args.router), gate)
    print(json.dumps(verdict, indent=2))
    if not verdict["valid"]:
        return 2
    return 0 if verdict["holds"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
