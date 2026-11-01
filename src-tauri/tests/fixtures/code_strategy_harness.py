"""The plugin's recomputed edit strategy against the runtime's own.

Run by `tests/code_timeline.rs`:

    python code_strategy_harness.py <hermes-agent dir> <plugin> [local|minimal]

with the pinned runtime's own Python and source (`local`: its real
`LocalEnvironment`), or, where the runtime is not installed (CI), with any
Python 3 and the files of the pinned source vendored in
`fixtures/hermes-pinned/` (`minimal`: a stand-in terminal backend that runs
the command the same way and decodes its output the same way, UTF-8 with
errors replaced and no line ending translated). Where the runtime is
installed the test runs both and requires the same answers, so the stand-in
is held to the real backend.

For each case of the corpus below, a fresh folder gets the case's files; the
plugin's `strategy_of` is asked first (it reads, never writes); then the
runtime's real `patch` path runs on the same folder (`patch_replace` or
`patch_v4a` of `ShellFileOperations` over a `LocalEnvironment`), with
`fuzzy_find_and_replace` wrapped to record the strategy of every match of the
apply phase. The runtime's strategy is the weakest of those (the plugin's
rule for a multi-hunk patch), `None` when the patch failed. One JSON line per
case: its name, both strategies, and whether they agree.
"""

import importlib.util
import json
import os
import shutil
import sys
import tempfile

hermes_dir, plugin_path = sys.argv[1], sys.argv[2]
backend = sys.argv[3] if len(sys.argv) > 3 else "local"
sys.path.insert(0, hermes_dir)
os.environ.setdefault("HERMES_HOME", tempfile.mkdtemp(prefix="subrosa-harness-home-"))

spec = importlib.util.spec_from_file_location("subrosa_code", plugin_path)
plugin = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plugin)

import subprocess  # noqa: E402

import tools.fuzzy_match as fuzzy_match  # noqa: E402
import tools.patch_parser as patch_parser  # noqa: E402
from tools.file_operations import ShellFileOperations  # noqa: E402


class MinimalEnvironment:
    """The terminal backend's contract as `ShellFileOperations` uses it:
    `execute(command, cwd, timeout, stdin_data)` returning the combined
    output, decoded as `LocalEnvironment` decodes it, and the exit code."""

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

CASES = [
    {
        "name": "exact",
        "files": {"a.py": "def a():\n    return 1\n"},
        "args": {"mode": "replace", "path": "a.py", "old_string": "    return 1", "new_string": "    return 2"},
    },
    {
        "name": "trailing spaces",
        "files": {"a.py": "def a():   \n    return 1  \n"},
        "args": {"mode": "replace", "path": "a.py", "old_string": "def a():\n    return 1", "new_string": "def a():\n    return 2"},
    },
    {
        "name": "indentation",
        "files": {"a.py": "class A:\n        def a(self):\n            return 1\n"},
        "args": {
            "mode": "replace",
            "path": "a.py",
            "old_string": "def a(self):\n    return 1",
            "new_string": "def a(self):\n    return 2",
        },
    },
    {
        "name": "byte order mark",
        "files": {"a.py": BOM + "first = 1   \nsecond = 2\n"},
        "args": {"mode": "replace", "path": "a.py", "old_string": "first = 1\nsecond = 2", "new_string": "first = 3\nsecond = 2"},
    },
    {
        "name": "windows line endings",
        "files": {"a.txt": "one\r\ntwo\r\nthree\r\n"},
        "args": {"mode": "replace", "path": "a.txt", "old_string": "one\ntwo", "new_string": "one\n2"},
    },
    {
        "name": "smart quotes",
        "files": {"a.md": "He said \u201chello\u201d to me.\n"},
        "args": {"mode": "replace", "path": "a.md", "old_string": 'He said "hello" to me.', "new_string": "He said hi."},
    },
    {
        "name": "no match",
        "files": {"a.py": "x = 1\n"},
        "args": {"mode": "replace", "path": "a.py", "old_string": "y = 2", "new_string": "y = 3"},
    },
    {
        "name": "replace all",
        "files": {"a.py": "x = 1\nx = 1\n"},
        "args": {"mode": "replace", "path": "a.py", "old_string": "x = 1", "new_string": "x = 2", "replace_all": True},
    },
    {
        "name": "missing file",
        "files": {},
        "args": {"mode": "replace", "path": "nowhere.py", "old_string": "a", "new_string": "b"},
    },
    {
        "name": "v4a exact",
        "files": {"a.py": "def a():\n    return 1\n"},
        "args": {
            "mode": "patch",
            "patch": "*** Begin Patch\n*** Update File: a.py\n@@\n def a():\n-    return 1\n+    return 2\n*** End Patch\n",
        },
    },
    {
        "name": "v4a two hunks, the second tolerant",
        "files": {"a.py": "def a():\n    return 1\n\n\ndef b():   \n    return 2   \n"},
        "args": {
            "mode": "patch",
            "patch": (
                "*** Begin Patch\n*** Update File: a.py\n@@\n def a():\n-    return 1\n+    return 10\n"
                "@@\n def b():\n-    return 2\n+    return 20\n*** End Patch\n"
            ),
        },
    },
    {
        "name": "v4a addition then update",
        "files": {"a.py": "import os\n\ndef a():\n    return 1\n"},
        "args": {
            "mode": "patch",
            "patch": (
                "*** Begin Patch\n*** Update File: a.py\n@@ import os\n+import sys\n"
                "@@\n def a():\n-    return 1\n+    return sys.maxsize\n*** End Patch\n"
            ),
        },
    },
    {
        "name": "v4a byte order mark",
        "files": {"a.py": BOM + "first = 1\nsecond = 2\n"},
        "args": {
            "mode": "patch",
            "patch": "*** Begin Patch\n*** Update File: a.py\n@@\n-first = 1\n+first = 3\n second = 2\n*** End Patch\n",
        },
    },
    {
        "name": "v4a missing file",
        "files": {},
        "args": {
            "mode": "patch",
            "patch": "*** Begin Patch\n*** Update File: gone.py\n@@\n-a\n+b\n*** End Patch\n",
        },
    },
    {
        "name": "v4a hunk that does not match",
        "files": {"a.py": "x = 1\n"},
        "args": {
            "mode": "patch",
            "patch": "*** Begin Patch\n*** Update File: a.py\n@@\n-y = 1\n+y = 2\n*** End Patch\n",
        },
    },
    {
        "name": "v4a add and update in one patch",
        "files": {"a.py": "x = 1\n"},
        "args": {
            "mode": "patch",
            "patch": (
                "*** Begin Patch\n*** Add File: b.py\n+y = 1\n"
                "*** Update File: a.py\n@@\n-x = 1\n+x = 2\n*** End Patch\n"
            ),
        },
    },
]

# A hunk whose text an earlier addition-only hunk of the same patch
# duplicates: validation (which does not insert additions) finds it once,
# the apply phase finds it twice and falls back on the hunk's context hint,
# searching a window around it (`_apply_update`'s `context_hint` branch).
_FILLER = "".join(f"# filler line {i:04d} padding padding\n" for i in range(80))
CASES += [
    {
        "name": "v4a context hint fallback",
        "files": {"a.py": "TOP\ndef a():\n    return 1\n" + _FILLER + "MARK\n"},
        "args": {
            "mode": "patch",
            "patch": (
                "*** Begin Patch\n*** Update File: a.py\n@@ MARK @@\n+def a():\n+    return 1\n"
                "@@ TOP @@\n def a():\n-    return 1\n+    return 2\n*** End Patch\n"
            ),
        },
    },
    {
        "name": "v4a context hint fallback, tolerant",
        "files": {"a.py": "TOP\ndef a():   \n    return 1   \n" + _FILLER + "MARK\n"},
        "args": {
            "mode": "patch",
            "patch": (
                "*** Begin Patch\n*** Update File: a.py\n@@ MARK @@\n+def a():   \n+    return 1   \n"
                "@@ TOP @@\n def a():\n-    return 1\n+    return 2\n*** End Patch\n"
            ),
        },
    },
]

recorded = []
phase = {"name": "idle"}
original_fuzzy = fuzzy_match.fuzzy_find_and_replace
original_validate = patch_parser._validate_operations


def recording_fuzzy(*args, **kwargs):
    result = original_fuzzy(*args, **kwargs)
    if phase["name"] == "apply":
        recorded.append(result)
    return result


def recording_validate(*args, **kwargs):
    phase["name"] = "validate"
    try:
        return original_validate(*args, **kwargs)
    finally:
        phase["name"] = "apply"


for case in CASES:
    folder = tempfile.mkdtemp(prefix="subrosa-harness-")
    try:
        for name, text in case["files"].items():
            with open(os.path.join(folder, name), "wb") as handle:
                handle.write(text.encode("utf-8"))
        os.environ["TERMINAL_CWD"] = folder
        ours = plugin.strategy_of("patch", dict(case["args"]))

        operations = ShellFileOperations(environment(folder), cwd=folder)
        recorded.clear()
        fuzzy_match.fuzzy_find_and_replace = recording_fuzzy
        patch_parser._validate_operations = recording_validate
        args = case["args"]
        try:
            if args["mode"] == "replace":
                phase["name"] = "apply"
                result = operations.patch_replace(
                    args["path"], args["old_string"], args["new_string"], bool(args.get("replace_all"))
                )
            else:
                phase["name"] = "idle"
                result = operations.patch_v4a(args["patch"])
        finally:
            fuzzy_match.fuzzy_find_and_replace = original_fuzzy
            patch_parser._validate_operations = original_validate
            phase["name"] = "idle"
        failed = bool(getattr(result, "error", None)) or not getattr(result, "success", False)
        used = [strategy for (_, count, strategy, error) in recorded if count and not error]
        theirs = None if failed else plugin._weakest(used)
        print(json.dumps({"case": case["name"], "plugin": ours, "runtime": theirs, "same": ours == theirs}))
    finally:
        shutil.rmtree(folder, ignore_errors=True)
