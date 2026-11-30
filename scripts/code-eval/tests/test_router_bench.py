"""The router's gate, replayed on written results (no paid call).

Every escape the independent audit of lot C8.6 found (a re-run that replaces
the first attempt, a cost of zero, records of another model or suite, a bench
error that takes a pair out, another rubric on the command line) is a case
here, and each must make the measure invalid or the gate fail."""

import copy
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import pytest  # noqa: E402
import router_bench as rb  # noqa: E402
from codeeval import tasks  # noqa: E402

GATE = rb.load_gate()
TASKS = tasks.load("gate20")
BASELINE_ARM = GATE["arms"]["baseline"]
ROUTER_ARM = GATE["arms"]["router"]


def arm(resolved: int, cost_each: float, which: dict = BASELINE_ARM) -> list[dict]:
    return [
        {
            "task": t.id,
            "suite": t.suite,
            "pass": 1,
            "engine": which["engine"],
            "model": which["model"],
            "resolved": i < resolved,
            "cost_usd": cost_each,
        }
        for i, t in enumerate(TASKS)
    ]


def router(resolved: int, cost_each: float) -> list[dict]:
    return arm(resolved, cost_each, ROUTER_ARM)


def test_the_rubric_is_the_plans_gate():
    assert GATE["gate"]["cost_per_resolved_reduction_min"] == 0.3
    assert GATE["gate"]["pass_at_1_drop_max_points"] == 2.0
    assert len(rb.tasks.gate20_ids()) == GATE["gate"]["tasks"] == 20


def test_a_cheaper_arm_with_as_many_resolved_holds():
    verdict = rb.score(arm(10, 0.5), router(10, 0.3), GATE)
    assert verdict["valid"] and verdict["holds"]
    assert abs(verdict["reduction"] - 0.4) < 1e-9


def test_thirty_percent_is_the_edge():
    assert rb.score(arm(10, 1.0), router(10, 0.7), GATE)["holds"]
    assert not rb.score(arm(10, 1.0), router(10, 0.71), GATE)["holds"]


def test_one_task_fewer_is_five_points_and_fails():
    verdict = rb.score(arm(10, 1.0), router(9, 0.1), GATE)
    assert verdict["valid"] and not verdict["holds"]
    assert verdict["drop_points"] == 5.0


def test_cost_per_resolved_counts_the_failures_money():
    assert rb.score(arm(10, 1.0), router(10, 0.69), GATE)["holds"]
    assert not rb.score(arm(12, 1.0), router(9, 0.69), GATE)["holds"]


def test_an_unresolved_measure_is_invalid_not_passed():
    assert not rb.score(arm(10, 1.0), router(0, 0.1), GATE)["valid"]
    assert not rb.score(arm(5, 1.0), router(5, 0.1), GATE)["valid"]


# --- D4: the escapes of the audit --------------------------------------------


def test_a_rerun_appended_does_not_replace_the_first_attempt():
    base = arm(10, 1.0)
    rout = router(10, 0.5)
    failed = [r for r in rout if not r["resolved"]][:4]
    verdict = rb.score(base, rout + [dict(r, resolved=True, cost_usd=0.5) for r in failed], GATE)
    assert not verdict["valid"] and not verdict["holds"]
    assert "two records" in verdict["reasons"][0]


def test_a_second_pass_is_not_scored():
    rout = router(10, 0.5)
    rout[3]["pass"] = 2
    assert not rb.score(arm(10, 1.0), rout, GATE)["valid"]


def test_a_cost_of_zero_or_absent_is_not_free():
    for cost in (0.0, None, -1.0, float("nan"), "0.1", True):
        rout = router(10, 0.5)
        rout[0]["cost_usd"] = cost
        verdict = rb.score(arm(10, 1.0), rout, GATE)
        assert not verdict["valid"], cost
    assert not rb.score(arm(10, 1.0), router(10, 0.0), GATE)["valid"]
    base = arm(10, 1.0)
    base[0]["cost_usd"] = 0
    assert not rb.score(base, router(10, 0.1), GATE)["valid"]


def test_records_of_another_model_engine_or_suite_are_refused():
    other = copy.deepcopy(router(10, 0.3))
    other[0]["model"] = "claude-opus-5-5"
    assert not rb.score(arm(10, 1.0), other, GATE)["valid"]
    other = router(10, 0.3)
    other[1]["engine"] = "someone-else"
    assert not rb.score(arm(10, 1.0), other, GATE)["valid"]
    other = router(10, 0.3)
    other[2]["suite"] = "other"
    assert not rb.score(arm(10, 1.0), other, GATE)["valid"]
    # The router's records scored as the baseline's, and the reverse.
    assert not rb.score(router(10, 1.0), router(10, 0.3), GATE)["valid"]
    assert not rb.score(arm(10, 1.0), arm(10, 0.3), GATE)["valid"]


def test_a_task_that_is_not_the_rubrics_or_a_missing_one_is_refused():
    rout = router(10, 0.3)
    rout[0]["task"] = "not-a-task"
    assert not rb.score(arm(10, 1.0), rout, GATE)["valid"]
    assert not rb.score(arm(10, 1.0), router(10, 0.3)[:-2], GATE)["valid"]
    assert not rb.score(arm(10, 1.0), [], GATE)["valid"]


def test_two_bench_errors_count_as_failures_of_their_arm():
    base = arm(10, 1.0)
    rout = router(10, 0.3)
    for r in rout[:2]:  # two resolved attempts turned into bench errors
        r["bench_error"] = "engine: timeout in the oracle"
        r["resolved"] = None
        r["cost_usd"] = None
    verdict = rb.score(base, rout, GATE)
    assert verdict["paired"] == 20
    assert verdict["pass_at_1"]["router"] == 40.0
    assert verdict["valid"] and not verdict["holds"]


def test_a_bench_error_with_a_cost_counts_its_own_cost():
    rout = router(10, 0.3)
    rout[15]["bench_error"] = "check: broke"
    rout[15]["resolved"] = None
    rout[15]["cost_usd"] = 0.9
    verdict = rb.score(arm(10, 1.0), rout, GATE)
    assert verdict["valid"]
    total = 0.3 * 19 + 0.9
    assert abs(verdict["cost_per_resolved"]["router"] - total / 10) < 1e-9


def test_the_same_file_for_both_arms_does_not_hold():
    assert not rb.score(arm(10, 1.0), arm(10, 1.0), GATE)["holds"]


def write(path: Path, records: list[dict]) -> Path:
    path.write_text("\n".join(json.dumps(r) for r in records))
    return path


def test_another_rubric_on_the_command_line_is_refused(tmp_path, capsys):
    other = copy.deepcopy(GATE)
    other["gate"]["cost_per_resolved_reduction_min"] = 0.0
    other["gate"]["pass_at_1_drop_max_points"] = 100
    rubric = tmp_path / "g.json"
    rubric.write_text(json.dumps(other))
    base = write(tmp_path / "b.jsonl", arm(10, 1.0))
    rout = write(tmp_path / "r.jsonl", router(9, 1.2))
    assert rb.main(["score", str(base), str(rout)]) == 1
    assert rb.main(["score", str(base), str(rout), "--gate", str(rubric)]) == 2
    assert "hash differs" in capsys.readouterr().out
    # The committed one, spelled out, is accepted.
    assert rb.main(["score", str(base), str(rout), "--gate", str(rb.GATE_FILE)]) == 1


def test_the_rubric_bytes_are_the_committed_ones():
    # A change of the rubric is a new version and a new hash in the script.
    import hashlib

    assert hashlib.sha256(rb.GATE_FILE.read_bytes()).hexdigest() == rb.GATE_SHA256


def test_the_router_arm_says_what_it_measures_and_does_not_separate():
    measures = ROUTER_ARM["measures"]
    for word in ("model", "oracle", "router"):
        assert word in measures
    assert "does not separate" in measures
    assert ROUTER_ARM["does_not_separate"]
    assert GATE["gate"]["attempts"] and GATE["gate"]["bench_error"]


def test_the_plan_prints_two_commands_and_runs_nothing(capsys):
    assert rb.main(["plan"]) == 0
    out = capsys.readouterr().out
    assert out.count("run.py") == 2 and "not run" in out


# --- third pass: a bench error is retried once, and the suite is pinned --------


def test_the_suite_is_pinned_by_a_hash_in_the_rubric(monkeypatch):
    assert GATE["suite_sha256"] == rb.suite_hash("gate20")
    # One task swapped for another of the bench: not the same measure.
    real = rb.tasks.load

    def swapped(selection):
        listing = real(selection)
        other = next(t for t in real("all") if t.id not in {x.id for x in listing})
        return [other, *listing[1:]]

    monkeypatch.setattr(rb.tasks, "load", swapped)
    verdict = rb.score(arm(10, 1.0), router(10, 0.3), GATE)
    assert not verdict["valid"]
    assert "hash differs" in verdict["reasons"][0]


def retried(records: list[dict], index: int, **fields) -> None:
    """Makes records[index] what run.py writes for the retry of a bench error."""
    records[index].update(
        {"resumed": 1, "resumed_from": "engine: the bench broke", "resumed_cost_usd": 0.2}, **fields
    )


def test_the_retry_of_a_bench_error_is_scored_with_the_broken_attempts_cost():
    rout = router(10, 0.3)
    retried(rout, 0)
    verdict = rb.score(arm(10, 1.0), rout, GATE)
    assert verdict["valid"], verdict
    assert abs(verdict["cost_per_resolved"]["router"] - (0.3 * 20 + 0.2) / 10) < 1e-9


def test_a_retry_that_failed_again_is_a_failed_attempt():
    rout = router(10, 0.3)
    retried(rout, 3, bench_error="check: broke again", resolved=None, cost_usd=None)
    verdict = rb.score(arm(10, 1.0), rout, GATE)
    assert verdict["valid"] and verdict["paired"] == 20


def test_any_other_second_attempt_is_still_refused():
    for fields in (
        {"resumed": 2},
        {"resumed": True},
        {"resumed": 1, "resumed_from": ""},
        {"resumed": 1, "resumed_from": "resolved: yes"},
        {"resumed": 1, "resumed_from": "engine: x", "resumed_cost_usd": -1},
        {"resumed": 1, "resumed_from": "engine: x", "resumed_cost_usd": float("nan")},
        {"resumed_from": "engine: x"},
        {"resumed_cost_usd": 0.1},
    ):
        rout = router(10, 0.3)
        rout[0].update(fields)
        assert not rb.score(arm(10, 1.0), rout, GATE)["valid"], fields
    # Two records for one task stay refused, retry mark or not.
    rout = router(10, 0.3)
    again = dict(rout[0], resumed=1, resumed_from="engine: x", resumed_cost_usd=0.0)
    assert not rb.score(arm(10, 1.0), rout + [again], GATE)["valid"]
