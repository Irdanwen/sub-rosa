"""The content the plugin's edit veto parses against what the runtime writes.

Run by `tests/code_structure.rs`:

    python code_veto_harness.py <hermes-agent dir> <plugin> [local|minimal]

like `code_strategy_harness.py` (same backends, same vendored source). For
each case of the corpus below, a fresh folder gets the case's files; the
plugin's `edits_of` says what the call would leave (it reads, never
writes); then the runtime's real tool runs on the same folder (`patch_replace`,
`patch_v4a` or `write_file` of `ShellFileOperations`), and every file the
plugin predicted is compared with the file on disk, a leading byte order
mark and the line endings set aside (neither changes whether a file
parses). A call the runtime refuses must be one the plugin predicts
nothing for, or predicts for files the runtime left as they were. One JSON
line per case: its name, whether they agree, and why not.
"""

import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile

hermes_dir, plugin_path = sys.argv[1], sys.argv[2]
backend = sys.argv[3] if len(sys.argv) > 3 else "local"
sys.path.insert(0, hermes_dir)
os.environ.setdefault("HERMES_HOME", tempfile.mkdtemp(prefix="subrosa-harness-home-"))

spec = importlib.util.spec_from_file_location("subrosa_code", plugin_path)
plugin = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plugin)

from tools.file_operations import LintResult, ShellFileOperations  # noqa: E402

# Lint and language servers run after the write and change nothing written;
# they are off here (the vendored source has no linters, and a language
# server would only slow the corpus down).
ShellFileOperations._check_lint_delta = lambda self, *a, **k: LintResult(skipped=True)
ShellFileOperations._check_lint = lambda self, *a, **k: LintResult(skipped=True)
ShellFileOperations._maybe_lsp_diagnostics = lambda self, *a, **k: ""
ShellFileOperations._snapshot_lsp_baseline = lambda self, *a, **k: None
ShellFileOperations._lsp_handles_extension = lambda self, *a, **k: False


class MinimalEnvironment:
    """The terminal backend's contract, as in code_strategy_harness.py."""

    def __init__(self, cwd):
        self.cwd = cwd

    def execute(self, command, cwd=None, timeout=None, stdin_data=None, **_):
        done = subprocess.run(
            ["bash", "-c", command],
            cwd=cwd or self.cwd,
            input=stdin_data.encode("utf-8") if stdin_data is not None else None,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            timeout=timeout,
        )
        return {"output": done.stdout.decode("utf-8", errors="replace"), "returncode": done.returncode}


def environment(folder):
    if backend == "minimal":
        return MinimalEnvironment(folder)
    from tools.environments.local import LocalEnvironment

    return LocalEnvironment(cwd=folder)


BOM = "\ufeff"


def v4a(*lines):
    return "*** Begin Patch\n" + "".join(line + "\n" for line in lines) + "*** End Patch\n"


CASES = [
    {
        "name": "replace exact",
        "files": {"a.rs": "fn a() -> u8 {\n    1\n}\n"},
        "tool": "patch",
        "args": {"mode": "replace", "path": "a.rs", "old_string": "    1\n}", "new_string": "    (1\n}"},
    },
    {
        "name": "replace tolerant (indentation)",
        "files": {"a.py": "class A:\n        def a(self):\n            return 1\n"},
        "tool": "patch",
        "args": {"mode": "replace", "path": "a.py", "old_string": "def a(self):\n    return 1", "new_string": "def a(self):\n    return (1"},
    },
    {
        "name": "replace all",
        "files": {"a.ts": "f(1);\nf(1);\n"},
        "tool": "patch",
        "args": {"mode": "replace", "path": "a.ts", "old_string": "f(1);", "new_string": "f(2;", "replace_all": True},
    },
    {
        "name": "replace in a file with a byte order mark",
        "files": {"a.js": BOM + "const a = 1;\nconst b = 2;\n"},
        "tool": "patch",
        "args": {"mode": "replace", "path": "a.js", "old_string": "const a = 1;", "new_string": "const a = ;"},
    },
    {
        "name": "replace in a file with windows line endings",
        "files": {"a.go": "package a\r\n\r\nfunc A() {\r\n}\r\n"},
        "tool": "patch",
        "args": {"mode": "replace", "path": "a.go", "old_string": "func A() {\n}", "new_string": "func A( {\n}"},
    },
    {
        "name": "replace that does not match",
        "files": {"a.py": "x = 1\n"},
        "tool": "patch",
        "args": {"mode": "replace", "path": "a.py", "old_string": "class Nowhere:\n    pass", "new_string": "y = ("},
    },
    {
        "name": "replace in a missing file",
        "files": {},
        "tool": "patch",
        "args": {"mode": "replace", "path": "gone.py", "old_string": "a", "new_string": "b"},
    },
    {
        "name": "v4a update",
        "files": {"a.py": "def a():\n    return 1\n"},
        "tool": "patch",
        "args": {"mode": "patch", "patch": v4a("*** Update File: a.py", "@@", " def a():", "-    return 1", "+    return (1")},
    },
    {
        "name": "v4a two hunks, the second tolerant",
        "files": {"a.py": "def a():\n    return 1\n\n\ndef b():   \n    return 2   \n"},
        "tool": "patch",
        "args": {
            "mode": "patch",
            "patch": v4a(
                "*** Update File: a.py", "@@", " def a():", "-    return 1", "+    return 10",
                "@@", " def b():", "-    return 2", "+    return [20",
            ),
        },
    },
    {
        "name": "v4a insertion after a context hint",
        "files": {"a.py": "import os\n\ndef a():\n    return 1\n"},
        "tool": "patch",
        "args": {"mode": "patch", "patch": v4a("*** Update File: a.py", "@@ import os", "+import sys(")},
    },
    {
        "name": "v4a insertion with a hint that is not there",
        "files": {"a.py": "x = 1\n"},
        "tool": "patch",
        "args": {"mode": "patch", "patch": v4a("*** Update File: a.py", "@@ import nothing", "+y = 2")},
    },
    {
        "name": "v4a add a file and update another",
        "files": {"a.rs": "fn a() {}\n"},
        "tool": "patch",
        "args": {
            "mode": "patch",
            "patch": v4a("*** Add File: b.rs", "+fn b( {}", "*** Update File: a.rs", "@@", "-fn a() {}", "+fn a() {"),
        },
    },
    {
        "name": "v4a move a file",
        "files": {"a.ts": "export const a = 1;\n"},
        "tool": "patch",
        "args": {"mode": "patch", "patch": v4a("*** Move File: a.ts -> b.ts")},
    },
    {
        "name": "v4a delete a file",
        "files": {"a.ts": "export const a = 1;\n", "b.ts": "export const b = 2;\n"},
        "tool": "patch",
        "args": {
            "mode": "patch",
            "patch": v4a("*** Delete File: a.ts", "*** Update File: b.ts", "@@", "-export const b = 2;", "+export const b = ;"),
        },
    },
    {
        "name": "v4a hunk that does not match",
        "files": {"a.py": "x = 1\n"},
        "tool": "patch",
        "args": {"mode": "patch", "patch": v4a("*** Update File: a.py", "@@", "-class Nowhere:", "-    pass", "+y = 2")},
    },
    {
        "name": "write a new file",
        "files": {},
        "tool": "write_file",
        "args": {"path": "src/new.py", "content": "def f(:\n    pass\n"},
    },
    {
        "name": "write over a file with a byte order mark",
        "files": {"a.css": BOM + "a { color: red; }\n"},
        "tool": "write_file",
        "args": {"path": "a.css", "content": "a { color: red; \n"},
    },
]


def normalized(text):
    if text is None:
        return None
    if text.startswith(BOM):
        text = text[len(BOM):]
    return text.replace("\r\n", "\n").replace("\r", "\n")


def on_disk(path):
    try:
        with open(path, "rb") as handle:
            return handle.read().decode("utf-8", errors="replace")
    except OSError:
        return None


for case in CASES:
    folder = tempfile.mkdtemp(prefix="subrosa-veto-harness-")
    try:
        for name, text in case["files"].items():
            with open(os.path.join(folder, name), "wb") as handle:
                handle.write(text.encode("utf-8"))
        os.environ["TERMINAL_CWD"] = folder
        tool, args = case["tool"], dict(case["args"])
        predicted = plugin.edits_of(tool, args)
        before = {path: on_disk(path) for path, _, _ in predicted or []}

        operations = ShellFileOperations(environment(folder), cwd=folder)
        if tool == "write_file":
            result = operations.write_file(os.path.join(folder, args["path"]), args["content"])
        elif args["mode"] == "replace":
            result = operations.patch_replace(
                args["path"], args["old_string"], args["new_string"], bool(args.get("replace_all"))
            )
        else:
            result = operations.patch_v4a(args["patch"])
        failed = bool(getattr(result, "error", None))
        problems = []
        for path, _, after in predicted or []:
            actual = on_disk(path)
            if failed:
                if actual != before[path]:
                    problems.append(f"{path}: the runtime refused yet changed it")
            elif normalized(actual) != normalized(after):
                problems.append(f"{path}: predicted {after!r}, written {actual!r}")
        if not failed and not predicted:
            problems.append("the runtime wrote, the plugin predicted nothing")
        print(json.dumps({
            "case": case["name"],
            "runtime_failed": failed,
            "predicted": len(predicted or []),
            "same": not problems,
            "problems": problems,
        }))
    finally:
        shutil.rmtree(folder, ignore_errors=True)
