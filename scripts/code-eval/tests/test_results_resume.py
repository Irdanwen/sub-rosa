"""The retry of a bench error replaces the broken record, once (lot C8.6,
third pass). A task that resolved or failed is never replaced."""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import pytest  # noqa: E402
import run as runner  # noqa: E402
from codeeval import results  # noqa: E402


def record(task="t1", **fields):
    return {"task": task, "pass": 1, "engine": "subrosa", "model": "m", **fields}


def lines(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def test_a_bench_error_is_replaced_in_place_and_keeps_its_cost(tmp_path):
    out = tmp_path / "r.jsonl"
    results.append(out, record("a", resolved=True, cost_usd=0.4))
    results.append(out, record("b", bench_error="engine: boom", cost_usd=0.25))
    assert results.done_keys(out) == {("a", 1)}
    assert results.bench_error_of(out, "b", 1)
    results.resume(out, record("b", resolved=True, cost_usd=0.3))
    got = lines(out)
    assert [r["task"] for r in got] == ["a", "b"]
    assert got[1]["resumed"] == 1 and got[1]["resumed_from"] == "engine: boom"
    assert got[1]["resumed_cost_usd"] == 0.25 and got[1]["cost_usd"] == 0.3
    assert results.done_keys(out) == {("a", 1), ("b", 1)}
    assert abs(runner.spent(out) - 0.95) < 1e-9


def test_a_result_that_resolved_or_failed_is_never_replaced(tmp_path):
    out = tmp_path / "r.jsonl"
    results.append(out, record("a", resolved=True, cost_usd=0.4))
    results.append(out, record("b", resolved=False, cost_usd=0.4))
    before = out.read_text()
    for task in ("a", "b"):
        assert results.bench_error_of(out, task, 1) is None
        with pytest.raises(ValueError):
            results.resume(out, record(task, resolved=True, cost_usd=0.1))
    assert out.read_text() == before


def test_a_bench_error_is_retried_once_only(tmp_path):
    out = tmp_path / "r.jsonl"
    results.append(out, record("b", bench_error="prepare: x"))
    results.resume(out, record("b", bench_error="check: y"))
    assert ("b", 1) in results.done_keys(out)
    assert results.bench_error_of(out, "b", 1) is None
    with pytest.raises(ValueError):
        results.resume(out, record("b", resolved=True, cost_usd=0.1))
    assert len(lines(out)) == 1


def test_a_task_with_two_records_is_not_replaced(tmp_path):
    out = tmp_path / "r.jsonl"
    results.append(out, record("b", bench_error="x"))
    results.append(out, record("b", bench_error="y"))
    assert results.bench_error_of(out, "b", 1) is None
    with pytest.raises(ValueError):
        results.resume(out, record("b", resolved=True, cost_usd=0.1))


class FakeTask:
    def __init__(self, id):
        self.id = id
        self.suite = "swe"


def drive(monkeypatch, out, scripted):
    """run.py's main over fake tasks: no key is read, nothing is spent."""
    seen = []

    def run_one(task, pass_index, engine, run_name, slot):
        seen.append(task.id)
        return record(task.id, **scripted[task.id].pop(0))

    monkeypatch.setattr(runner.tasks, "load", lambda selection: [FakeTask("a"), FakeTask("b")])
    monkeypatch.setattr(runner.engines, "carpe_diem_key", lambda: "cdm_fake")
    monkeypatch.setattr(runner, "run_one", run_one)
    code = runner.main(["--model", "m", "--out", str(out), "--jobs", "1"], engine_factory=lambda *a: object())
    assert code == 0
    return seen


def test_run_py_retries_a_bench_error_once_in_place_and_never_a_result(tmp_path, monkeypatch):
    out = tmp_path / "r.jsonl"
    script = {
        "a": [{"resolved": False, "cost_usd": 0.4}],
        "b": [{"bench_error": "engine: boom", "cost_usd": 0.1}, {"bench_error": "check: again"}],
    }
    assert drive(monkeypatch, out, script) == ["a", "b"]
    # Second command: only the broken task runs, and replaces its record.
    assert drive(monkeypatch, out, script) == ["b"]
    got = lines(out)
    assert [r["task"] for r in got] == ["a", "b"] and got[1]["resumed"] == 1
    # Third command: the retry failed too, which is final. Nothing runs.
    assert drive(monkeypatch, out, script) == []
    assert len(lines(out)) == 2 and lines(out)[0].get("resumed") is None
