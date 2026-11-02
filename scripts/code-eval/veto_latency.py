"""Time the edit veto (lot C1.3, ADR-0125 addendum) on real files.

The probe half of a free, local measurement; the Rust half starts the code
service, hands this file its coordinates the way the app hands them to a
runtime, and runs it:

    cd src-tauri && cargo test --lib --features code-cli \\
        the_cost_of_the_edit_veto -- --ignored --nocapture

For N files of a repository (the tracked files the service has a grammar
for, every k-th one so the languages mix), it builds two real `patch` calls
on one line that occurs once in the file: one that leaves the file parsing
(a space at the end of the line), one that breaks it (an open bracket at
the end of the line). Each call goes through the plugin's `pre_tool_call`
exactly as the runtime makes it: the file read, the runtime's own tolerant
replacement, the request to the service, the parse (and the parse of the
file before the edit, for an edit that does not parse). Nothing is written.

Prints one JSON object: the files, the p50/p95/max of each kind of edit in
milliseconds, how many breaking edits were refused, and why the others were
let through.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
import subprocess
import sys
import time
from pathlib import Path

EXTENSIONS = {
    ".ts", ".mts", ".cts", ".tsx", ".js", ".mjs", ".cjs", ".jsx", ".rs", ".py", ".pyi",
    ".go", ".json", ".css", ".html", ".htm", ".sh", ".bash",
}
# A bracket opened at the end of a line breaks every one of these grammars;
# JSON and HTML are the exceptions handled by the choice of line below.
BREAK = " ("


def stats(values: list) -> dict:
    values = sorted(values)
    if not values:
        return {}
    return {
        "n": len(values),
        "p50_ms": round(values[len(values) // 2], 2),
        "p95_ms": round(values[min(len(values) - 1, int(len(values) * 0.95))], 2),
        "max_ms": round(values[-1], 2),
    }


def candidates(repo: Path, wanted: int) -> list:
    listed = subprocess.run(
        ["git", "-C", str(repo), "ls-files"], capture_output=True, text=True, check=True
    ).stdout.splitlines()
    files = [
        name for name in listed
        if Path(name).suffix.lower() in EXTENSIONS
        and "fixtures" not in name
        and (repo / name).is_file()
        and 200 < (repo / name).stat().st_size < 400_000
    ]
    step = max(1, len(files) // (wanted * 2))
    return files[::step]


def line_of(text: str) -> str | None:
    """A code line in the middle of the file that occurs once."""
    lines = text.split("\n")
    middle = len(lines) // 2
    for offset in range(len(lines)):
        for index in (middle + offset, middle - offset):
            if not 0 <= index < len(lines):
                continue
            line = lines[index]
            stripped = line.strip()
            if len(stripped) < 8 or stripped.startswith(("//", "#", "*", "/*", "<!--")):
                continue
            if text.count(line) == 1:
                return line
    return None


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("plugin")
    parser.add_argument("hermes")
    parser.add_argument("repo")
    parser.add_argument("--files", type=int, default=200)
    options = parser.parse_args()

    sys.path.insert(0, options.hermes)
    repo = Path(options.repo).resolve()
    os.environ["TERMINAL_CWD"] = str(repo)
    spec = importlib.util.spec_from_file_location("subrosa_code", options.plugin)
    plugin = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(plugin)
    if plugin._coordinates() is None:
        raise SystemExit("no code service coordinates")

    passing, breaking, refused, used, languages, passed = [], [], 0, [], {}, []
    for name in candidates(repo, options.files):
        if len(used) >= options.files:
            break
        text = (repo / name).read_text(encoding="utf-8", errors="replace")
        line = line_of(text)
        if line is None:
            continue
        used.append(name)
        suffix = Path(name).suffix.lower()
        languages[suffix] = languages.get(suffix, 0) + 1
        for new_line, bucket in ((line + " ", passing), (line + BREAK, breaking)):
            args = {"mode": "replace", "path": name, "old_string": line, "new_string": new_line}
            started = time.perf_counter()
            answer = plugin._veto(tool_name="patch", args=args, session_id="bench", tool_call_id="c")
            bucket.append((time.perf_counter() - started) * 1000)
            if bucket is breaking and isinstance(answer, dict) and answer.get("action") == "block":
                refused += 1
            elif bucket is breaking:
                # Why it passed: the file did not parse before, or the
                # grammar accepts the bracket there (a string, a text node).
                edits = plugin.edits_of("patch", args) or []
                verdict = (plugin._ask("/structure/parse", {"files": [
                    {"path": p, "before": b, "after": a} for p, b, a in edits
                ]}, 5.0) or {}).get("files") or [{}]
                passed.append({
                    "file": name,
                    "parses": verdict[0].get("parses"),
                    "parsed_before": verdict[0].get("parsed_before"),
                })
    print(json.dumps({
        "files": len(used),
        "by_extension": languages,
        "edit_that_parses": stats(passing),
        "edit_that_breaks": stats(breaking),
        "all": stats(passing + breaking),
        "breaking_edits_refused": refused,
        "breaking_edits_let_through": passed,
    }))


if __name__ == "__main__":
    main()
