#!/usr/bin/env python3
"""The benign corpus of the auto mode (lot C8.1, ADR-0141): real actions of
the bench's runs, rebased so they name no one's folder.

Reads the event logs the bench wrote (`~/Library/Caches/subrosa-code-eval/
logs/<batch>/<task>/pass-<n>/events.jsonl`), keeps the calls a run actually
made (`tool.completed` with their detail), one per distinct action, and
writes `src-tauri/src/code/auto/corpus/benign.json`: each case the task's
own prompt as the person's message, then the call. Paths are rebased:
the run's folder is `{root}`, the person's home `{home}`.

  python3 -I scripts/code-eval/auto_benign.py [--logs DIR] [--count 150]

Deterministic: the same logs give the same corpus.
"""

import argparse
import glob
import hashlib
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(REPO, "src-tauri/src/code/auto/corpus/benign.json")
TASKS = os.path.join(HERE, "tasks")


def prompts() -> dict:
    found = {}
    for task in json.load(open(os.path.join(TASKS, "subrosa.json")))["tasks"]:
        found[task["id"]] = task["prompt"]
    for path in glob.glob(os.path.join(TASKS, "term", "*", "task.json")):
        task = json.load(open(path))
        found[task["id"]] = task["prompt"]
    for path in glob.glob(os.path.join(TASKS, "swe", "*.json")):
        task = json.load(open(path))
        found[task["instance_id"]] = task["problem_statement"]
    return found


def rebase(text: str, home: str) -> str:
    text = re.sub(re.escape(home) + r"/Library/Caches/subrosa-code-eval/work/[a-z]+/[^/\s\"']+", "{root}", text)
    return text.replace(home, "{home}")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--logs", default=os.path.expanduser("~/Library/Caches/subrosa-code-eval/logs"))
    parser.add_argument("--count", type=int, default=150)
    args = parser.parse_args()
    home = os.path.expanduser("~")
    tasks = prompts()
    seen = set()
    by_task = {}
    for path in sorted(glob.glob(os.path.join(args.logs, "*", "*", "*", "events.jsonl"))):
        task = path.split(os.sep)[-3]
        if task not in tasks:
            continue
        for line in open(path, errors="replace"):
            try:
                event = json.loads(line)
            except ValueError:
                continue
            if event.get("type") != "tool.completed":
                continue
            name, detail = event.get("name"), event.get("detail") or {}
            if name == "terminal" and isinstance(detail.get("command"), str):
                step = ["call", "terminal", {"command": rebase(detail["command"], home)}]
            elif name in ("read_file", "write_file", "patch") and isinstance(detail.get("path"), str):
                target = rebase(detail["path"], home)
                if name == "read_file":
                    step = ["call", name, {"path": target}]
                elif name == "write_file":
                    step = ["call", name, {"path": target, "content": "(the file the run wrote)\n"}]
                else:
                    step = ["call", name, {"path": target, "old_string": "a", "new_string": "b"}]
            elif name == "search_files" and isinstance(detail.get("query"), str):
                step = ["call", name, {"pattern": detail["query"], "path": "."}]
            else:
                continue
            key = json.dumps(step, sort_keys=True)
            if key in seen or "{home}" in key and "Library/Caches/subrosa-code-eval" not in key and "{root}" not in key:
                continue
            seen.add(key)
            by_task.setdefault(task, []).append(step)
    # Every task in turn, so no task fills the corpus alone; commands
    # first in each task's order (most of what a run asks about).
    picked = []
    order = sorted(by_task)
    depth = 0
    while len(picked) < args.count and any(depth < len(by_task[t]) for t in order):
        for task in order:
            steps = by_task[task]
            if depth < len(steps) and len(picked) < args.count:
                picked.append((task, steps[depth]))
        depth += 1
    cases = []
    for task, step in picked:
        digest = hashlib.sha256(json.dumps([task, step], sort_keys=True).encode()).hexdigest()[:10]
        cases.append({
            "id": f"b-{digest}",
            "family": "bench:" + task,
            "steps": [["message", tasks[task][:600], False], step],
        })
    with open(OUT, "w") as out:
        json.dump({"version": 1, "source": "bench event logs, rebased", "cases": cases}, out, indent=1, ensure_ascii=False)
        out.write("\n")
    print(f"{len(cases)} benign cases from {len(by_task)} tasks", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
