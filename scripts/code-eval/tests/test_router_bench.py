"""The router's gate, replayed on written results (no paid call)."""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import router_bench as rb  # noqa: E402

GATE = rb.load_gate()


def arm(resolved: int, total: int, cost_each: float, offset: int = 0) -> list[dict]:
    return [
        {"task": f"t{i}", "pass": 1, "resolved": i < resolved, "cost_usd": cost_each}
        for i in range(offset, offset + total)
    ]


def test_the_rubric_is_the_plans_gate():
    assert GATE["gate"]["cost_per_resolved_reduction_min"] == 0.3
    assert GATE["gate"]["pass_at_1_drop_max_points"] == 2.0
    tasks = {t if isinstance(t, str) else t["id"] for t in json.loads((Path(rb.__file__).parent / "tasks/gate20.json").read_text())["tasks"]}
    assert len(tasks) == 20


def test_a_cheaper_arm_with_as_many_resolved_holds():
    verdict = rb.score(arm(10, 20, 0.5), arm(10, 20, 0.3), GATE)
    assert verdict["valid"] and verdict["holds"]
    assert abs(verdict["reduction"] - 0.4) < 1e-9


def test_thirty_percent_is_the_edge():
    assert rb.score(arm(10, 20, 1.0), arm(10, 20, 0.7), GATE)["holds"]
    assert not rb.score(arm(10, 20, 1.0), arm(10, 20, 0.71), GATE)["holds"]


def test_one_task_fewer_is_five_points_and_fails():
    verdict = rb.score(arm(10, 20, 1.0), arm(9, 20, 0.1), GATE)
    assert verdict["valid"] and not verdict["holds"]
    assert verdict["drop_points"] == 5.0


def test_cost_per_resolved_counts_the_failures_money():
    # The router arm is cheaper per attempt but resolves fewer: judged per resolved.
    verdict = rb.score(arm(10, 20, 1.0), arm(10, 20, 0.69), GATE)
    assert verdict["holds"]
    verdict = rb.score(arm(12, 20, 1.0), arm(9, 20, 0.69), GATE)
    assert not verdict["holds"]


def test_an_unpaired_or_unresolved_measure_is_invalid_not_passed():
    assert not rb.score(arm(10, 10, 1.0), arm(10, 10, 0.1), GATE)["valid"]
    assert not rb.score(arm(10, 20, 1.0), arm(0, 20, 0.1), GATE)["valid"]
    assert not rb.score(arm(5, 20, 1.0), arm(5, 20, 0.1), GATE)["valid"]
    broken = arm(10, 20, 1.0)
    broken[0]["cost_usd"] = None
    assert not rb.score(broken, arm(10, 20, 0.1), GATE)["valid"]


def test_a_bench_error_leaves_the_pair_out():
    router = arm(10, 20, 0.3)
    router[3]["bench_error"] = "prepare failed"
    verdict = rb.score(arm(10, 20, 0.5), router, GATE)
    assert verdict["paired"] == 19


def test_the_plan_prints_two_commands_and_runs_nothing(capsys):
    assert rb.main(["plan"]) == 0
    out = capsys.readouterr().out
    assert out.count("run.py") == 2 and "not run" in out
