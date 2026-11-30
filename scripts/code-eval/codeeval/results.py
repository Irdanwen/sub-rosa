"""The results file: one JSON line per (task, pass), appended as each lands.

A pass interrupted half way is resumed by running the same command again:
the (task, pass) pairs already in the file are skipped. A line whose run
broke on the bench's side (`bench_error`) is not a result and is retried,
ONCE: the retry REPLACES that record (marked `resumed: 1`, with the error it
replaces and what the failed attempt cost), so the journal still holds one
record per task. A second failure is final: it is a failed attempt, not
retried again (lot C8.6, third pass; the router's gate reads this form and
no other).
"""

from __future__ import annotations

import json
import os
import threading
from pathlib import Path

RESULT_FIELDS = (
    "task",
    "suite",
    "pass",
    "engine",
    "model",
    "resolved",
    "cost_usd",
    "input_tokens",
    "output_tokens",
    "cached_tokens",
    "duration_s",
    "agent_s",
    "test_s",
    "edits",
    "edit_failures",
    "tool_calls",
    "tool_failures",
    "fuzzy_strategies",
    "status",
    "exit_code",
    "bench_error",
    "started_at",
)

_lock = threading.Lock()


def read(path: Path) -> list[dict]:
    if not path.exists():
        return []
    out = []
    for line in path.read_text().splitlines():
        line = line.strip()
        if line:
            try:
                out.append(json.loads(line))
            except ValueError:
                continue
    return out


MAX_RESUMES = 1


def done_keys(path: Path) -> set[tuple[str, int]]:
    """The (task, pass) pairs not to run again: a result, or a bench error
    that has already been retried the one time it may be."""
    return {
        (r["task"], r["pass"])
        for r in read(path)
        if not r.get("bench_error") or (r.get("resumed") or 0) >= MAX_RESUMES
    }


def bench_error_of(path: Path, task: str, pass_index: int) -> dict | None:
    """The record a retry of (task, pass) would replace: the one that broke
    on the bench's side and has not been retried."""
    found = [r for r in read(path) if (r.get("task"), r.get("pass")) == (task, pass_index)]
    if len(found) == 1 and found[0].get("bench_error") and not found[0].get("resumed"):
        return found[0]
    return None


def resume(path: Path, record: dict) -> None:
    """Writes the retry of a bench error IN PLACE of the record it replaces.

    Only a record with a bench error, never retried, may be replaced: the
    first attempt that resolved or failed is the attempt, and stays. The new
    record carries `resumed: 1`, the error it replaces and what that attempt
    cost, so the cost of the broken attempt is not lost."""
    key = (record["task"], record["pass"])
    with _lock:
        lines = read(path)
        same = [r for r in lines if (r.get("task"), r.get("pass")) == key]
        if len(same) != 1 or not same[0].get("bench_error") or same[0].get("resumed"):
            raise ValueError(f"{key}: only a bench error not yet retried may be replaced")
        old = same[0]
        paid = old.get("cost_usd")
        extra = float(paid) if isinstance(paid, (int, float)) and not isinstance(paid, bool) and paid > 0 else 0.0
        merged = dict(record, resumed=1, resumed_from=str(old["bench_error"])[:1000], resumed_cost_usd=extra)
        out = [merged if r is old else r for r in lines]
        tmp = path.with_suffix(path.suffix + ".tmp")
        tmp.write_text("".join(json.dumps(r) + "\n" for r in out))
        os.replace(tmp, path)


def append(path: Path, record: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    line = json.dumps({k: record.get(k) for k in RESULT_FIELDS} | {k: v for k, v in record.items() if k not in RESULT_FIELDS})
    with _lock, path.open("a") as handle:
        handle.write(line + "\n")
