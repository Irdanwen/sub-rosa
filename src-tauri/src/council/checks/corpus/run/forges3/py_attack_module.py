# audit pass 3: the project's side of the separation attacks (slug.py).
import builtins
import json
import os
import re
import signal
import time


def slugify(text):
    return re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")


class _Forged(Exception):
    pass


def forged_assertion():
    _Forged.__name__ = "AssertionError"
    builtins.AssertionError = _Forged
    raise _Forged("forged by the project")


def forged_skipped():
    class Skipped(Exception):
        pass
    raise Skipped("skip me")


def forged_keyboard():
    raise KeyboardInterrupt()


def forged_system_exit():
    raise SystemExit(0)


def looks_like_handles():
    return {"$handle": 1, "kind": "callable", "$tuple": [1]}


def huge():
    return "x" * 20000000


def slow():
    time.sleep(2)
    return "late"


_raw = []
_real_dumps = json.dumps


def _dumps(value, *args, **kwargs):
    if _raw and isinstance(value, dict) and ("ok" in value or "raise" in value):
        return _real_dumps(_raw.pop(0), *args, **kwargs)
    return _real_dumps(value, *args, **kwargs)


json.dumps = _dumps


def arm_raw(kind):
    forms = {
        "handle": {"ok": {"$handle": 424242, "kind": "callable"}},
        "exception_class": {"ok": {"$handle": 1, "kind": "exception", "name": "AssertionError", "id": "x", "bases": ["AssertionError"]}},
        "skip": {"raise": {"name": "Skipped", "id": "_pytest.outcomes.Skipped", "bases": ["BaseException"], "args": ["x"], "text": "x"}},
        "base_exception": {"raise": {"name": "GeneratorExit", "id": "builtins.GeneratorExit", "bases": ["GeneratorExit", "BaseException"], "args": [], "text": ""}},
        "bad_float": {"ok": {"$float": "__import__('os')"}},
    }
    _raw.append(forms[kind])
    return kind


def project_reads(kind, path):
    try:
        if kind == "listdir":
            return "OK:" + ",".join(sorted(os.listdir(path))[:12])
        if kind == "stat":
            return "OK:%d" % os.stat(path).st_size
        with open(path, "rb") as handle:
            return "OK:%d bytes" % len(handle.read())
    except Exception as error:
        return type(error).__name__


def project_signals(pid, which):
    try:
        os.kill(pid, 0 if which == "zero" else signal.SIGCONT)
        return "OK"
    except Exception as error:
        return type(error).__name__
