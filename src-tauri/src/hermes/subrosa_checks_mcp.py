#!/usr/bin/env python3
"""MCP server running a project's checks for the agent runtime (lot C1.5).

The Sub Rosa app writes this script beside its other built-in servers and
registers it as `subrosa_checks`. It offers one tool, `run_checks`: called
without a command it lists the tests, lints and type checks Sub Rosa detected
in the run's working folder; called with one, it runs it and returns its exit
code, its duration and its output (the head and the tail when it is long).

It detects nothing and decides nothing itself. The runtime's `subrosa_code`
plugin asks the app's code service what the folder declares (the detection is
the app's, in Rust, from the folder's files) and puts the answer in the
call's arguments (`_subrosa_checks`) before any hook sees them; the plugin's
`pre_tool_call` then checks that the arguments still carry exactly that
answer and sends the command to the runtime's approval, keyed by the
command's fingerprint, so the person confirms each command once per folder.
This server runs only the command that answer names, in the folder's root.

It runs where the runtime runs it: a child of the agent runtime, inside the
same Seatbelt jail, with the runtime's toolchain environment (the app's MCP
entry passes the caches and Cargo's target folder through). It offers its
tool only to a runtime that has a working folder (`SUBROSA_CODE_FOLDER`),
runs only commands of the shapes detection produces, keeps at most the head
and the tail of their output in memory, and stops a check's whole process
group when the runtime cancels the call, when the check outlives its delay,
and when the server itself ends. Standard library only, so it runs on the
runtime's own interpreter.
"""

from __future__ import annotations

import json
import os
import re
import signal
import subprocess
import sys
import threading
import time
from typing import Any, Optional

PROTOCOL_VERSION = "2025-03-26"
SERVER_INFO = {"name": "subrosa-checks", "version": "0.2.0"}
TOOL_NAME = "run_checks"
RESOLVED_KEY = "_subrosa_checks"
FOLDER_ENV = "SUBROSA_CODE_FOLDER"
DEFAULT_TIMEOUT_S = 600
MAX_TIMEOUT_S = 1500
# What the model gets back from a long output: its beginning and its end;
# nothing more is ever held in memory.
HEAD_BYTES = 4000
TAIL_BYTES = 12000
READ_CHUNK = 65536
# After the group is asked to stop, how long it gets before it is killed,
# and how long a killed group is waited for.
TERM_GRACE_S = 2.0
KILL_WAIT_S = 5.0
UNRESOLVED = re.compile(r"^\$\{[^}]*\}$")
# The commands detection produces, and nothing else.
PACKAGE_MANAGERS = {"pnpm", "npm", "yarn", "bun"}
SCRIPTS = {"test", "lint", "check", "typecheck"}
MAKE_TARGETS = {"test", "check", "verify"}
FORMATTERS = {"biome", "prettier", "ruff", "rustfmt"}
# The most early cancellations kept for calls that never came.
MAX_CANCELLED = 256

TOOL = {
    "name": TOOL_NAME,
    "description": (
        "The working folder's own checks (tests, lints, type checks) as Sub Rosa "
        "detected them in its package.json scripts, Makefile, Cargo, pytest or Go "
        "setup. Call it without `command` to list them with their ids; call it with "
        "a `command` id to run that check in the folder and get its exit code, its "
        "duration and its output. The person confirms each command once per folder "
        "before its first run. If the person refuses a check, do not run that command "
        "another way: ask them what they want instead. A `format` entry confirms a "
        "formatter that is the project's own code, so it formats your edits."
    ),
    "inputSchema": {
        "type": "object",
        "properties": {
            "command": {
                "type": "string",
                "description": "The id of a detected check, e.g. `script:test` or `cargo:test`. Omit it to list them.",
            },
            "timeout_s": {
                "type": "integer",
                "description": f"Stop the check after this many seconds (default {DEFAULT_TIMEOUT_S}, at most {MAX_TIMEOUT_S}).",
            },
        },
        "additionalProperties": False,
    },
}

_write_lock = threading.Lock()
# The checks running, by request id: their process and their cancel signal.
_running: dict = {}
# Requests cancelled before their check was registered: never started. In
# arrival order (a dict), so the oldest is dropped first when full.
_cancelled: dict = {}
_running_lock = threading.Lock()


def _text(payload: Any, error: bool = False) -> dict:
    text = payload if isinstance(payload, str) else json.dumps(payload, ensure_ascii=False, indent=1)
    return {"isError": error, "content": [{"type": "text", "text": text}]}


def offered() -> bool:
    """A runtime with a working folder: the app's with a folder granted, or
    the code CLI's."""
    folder = os.environ.get(FOLDER_ENV) or ""
    return bool(folder) and not UNRESOLVED.match(folder) and os.path.isdir(folder)


def allowed(argv: list) -> bool:
    """Whether `argv` has one of the shapes detection produces."""
    if not argv or not all(isinstance(part, str) and part for part in argv):
        return False
    base = os.path.basename(argv[0])
    if len(argv) == 3 and argv[0] in PACKAGE_MANAGERS and argv[1] == "run":
        return argv[2] in SCRIPTS
    if len(argv) == 2 and argv[0] == "make":
        return argv[1] in MAKE_TARGETS
    if argv in (["cargo", "test"], ["cargo", "clippy"], ["go", "test", "./..."], ["uv", "run", "pytest"]):
        return True
    if len(argv) == 3 and base in ("python", "python3") and argv[1:] == ["-m", "pytest"]:
        return True
    return len(argv) == 2 and argv[1] == "--version" and base in FORMATTERS


class Output:
    """A check's output as it streams: the first HEAD_BYTES, the last
    TAIL_BYTES, and how much there was."""

    def __init__(self) -> None:
        self.head = bytearray()
        self.tail = bytearray()
        self.total = 0

    def add(self, chunk: bytes) -> None:
        self.total += len(chunk)
        room = HEAD_BYTES - len(self.head)
        if room > 0:
            self.head.extend(chunk[:room])
            chunk = chunk[room:]
        if chunk:
            self.tail.extend(chunk)
            if len(self.tail) > TAIL_BYTES:
                del self.tail[: len(self.tail) - TAIL_BYTES]

    def text(self) -> tuple:
        head = self.head.decode("utf-8", errors="replace")
        tail = self.tail.decode("utf-8", errors="replace")
        cut = self.total - len(self.head) - len(self.tail)
        if cut <= 0:
            return head + tail, False
        return head + f"\n[... {cut} bytes left out ...]\n" + tail, True


def _environment() -> dict:
    """The server's environment, without a value the runtime could not fill
    in (an unset `${VAR}` of the app's entry stays literal), and with `CI`
    set: no check waits for a person or opens a watcher."""
    env = {key: value for key, value in os.environ.items() if not UNRESOLVED.match(value or "")}
    env.pop("PYTHONUNBUFFERED", None)
    env["CI"] = "1"
    return env


def _group_alive(pgid: int) -> bool:
    try:
        os.killpg(pgid, 0)
    except ProcessLookupError:
        return False
    except OSError:
        return True
    return True


def _stop(process: subprocess.Popen) -> None:
    """Stops the check's whole process group (its pgid is its leader's pid,
    kept even once the leader is gone: a child it left running is stopped
    too): asked first, then killed, each waited for a bounded time."""
    pgid = process.pid
    for sig, grace in ((signal.SIGTERM, TERM_GRACE_S), (signal.SIGKILL, KILL_WAIT_S)):
        process.poll()
        if not _group_alive(pgid):
            return
        try:
            os.killpg(pgid, sig)
        except OSError:
            pass
        deadline = time.monotonic() + grace
        while time.monotonic() < deadline:
            process.poll()
            if not _group_alive(pgid):
                return
            time.sleep(0.05)


def stop_all() -> None:
    with _running_lock:
        running = [entry["process"] for entry in _running.values() if entry["process"] is not None]
    for process in running:
        _stop(process)


def run(check: dict, root: str, timeout_s: float, request_id: Any = None) -> Optional[dict]:
    """Runs one check in `root`, its output read as it comes. Returns None
    when the runtime cancelled it (no answer is due then)."""
    argv = [str(part) for part in check.get("argv") or []]
    started = time.monotonic()
    cancel = threading.Event()
    key = json.dumps(request_id)
    with _running_lock:
        if key in _cancelled:
            # Cancelled before it started: it never does.
            _cancelled.pop(key, None)
            return None
        _running[key] = {"process": None, "cancel": cancel}
    try:
        process = subprocess.Popen(
            argv,
            cwd=root,
            env=_environment(),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
    except OSError as error:
        with _running_lock:
            _running.pop(key, None)
        return {"command": " ".join(argv), "exit_code": None, "error": f"could not start: {error}"}
    with _running_lock:
        _running[key]["process"] = process
    output = Output()

    def read() -> None:
        fd = process.stdout.fileno()
        while True:
            try:
                chunk = os.read(fd, READ_CHUNK)
            except OSError:
                return
            if not chunk:
                return
            output.add(chunk)

    reader = threading.Thread(target=read, daemon=True)
    reader.start()
    timed_out = False
    try:
        while process.poll() is None:
            if cancel.wait(0.1):
                break
            if time.monotonic() - started > timeout_s:
                timed_out = True
                break
        # Always: the leader may be gone while a child it started still
        # runs in its group, holding the output open.
        _stop(process)
        reader.join(timeout=KILL_WAIT_S)
    finally:
        with _running_lock:
            _running.pop(key, None)
            _cancelled.pop(key, None)
        try:
            process.stdout.close()
        except OSError:
            pass
    if cancel.is_set():
        return None
    text, truncated = output.text()
    result = {
        "command": " ".join(argv),
        "id": check.get("id"),
        "exit_code": None if timed_out else process.returncode,
        "passed": (not timed_out) and process.returncode == 0,
        "duration_s": round(time.monotonic() - started, 2),
        "output": text,
        "truncated": truncated,
    }
    if timed_out:
        result["error"] = f"stopped after {timeout_s:g} s"
    return result


# The pytest shapes whose tests run apart in Auto (lot C8.1, pass 2, D5):
# a module of a new test is imported into the same process as the others
# and could patch the code under test before they run.
PYTEST_SHAPES = (["uv", "run", "pytest"],)
MAX_APART_FILES = 2000


def _pytest_shape(argv: list) -> bool:
    argv = [str(part) for part in argv or []]
    if argv in PYTEST_SHAPES:
        return True
    return len(argv) == 3 and os.path.basename(argv[0]) in ("python", "python3") and argv[1:] == ["-m", "pytest"]


def _apart_files(value: Any) -> Optional[list]:
    """The files of one side, as the app listed them: relative, each one
    made a path pytest cannot read as an option."""
    if not isinstance(value, list) or len(value) > MAX_APART_FILES:
        return None
    files = []
    for item in value:
        if not isinstance(item, str) or not item or "\0" in item or os.path.isabs(item) or ".." in item.split("/"):
            return None
        files.append("./" + item)
    return files


def run_apart(check: dict, root: str, timeout_s: float, apart: Any, request_id: Any = None) -> Optional[dict]:
    """A pytest check of a run in Auto that created tests: the tests that
    were there when the run's lock was laid run first, in a process of
    their own, then the run's new tests in another, so a new test module
    never shares a process with them. None when the runtime cancelled."""
    argv = [str(part) for part in check.get("argv") or []]
    before = _apart_files(apart.get("preexisting")) if isinstance(apart, dict) else None
    new = _apart_files(apart.get("new")) if isinstance(apart, dict) else None
    if before is None or new is None:
        return {"command": " ".join(argv), "exit_code": None, "passed": False,
                "error": "Sub Rosa could not tell this run's new tests from the project's: run_checks did not run them."}
    sides = {}
    for name, files in (("preexisting", before), ("new", new)):
        if not files:
            continue
        outcome = run({**check, "argv": argv + files}, root, timeout_s, request_id)
        if outcome is None:
            return None
        sides[name] = outcome
    passed = all(side.get("passed") for side in sides.values())
    return {
        "command": " ".join(argv),
        "id": check.get("id"),
        "apart": True,
        "note": "This run created tests: the project's own tests ran apart from the new ones, each in a process of its own. The project's tests decide; the new ones are yours.",
        "exit_code": 0 if passed else 1,
        "passed": passed,
        **sides,
    }


def cancel(request_id: Any) -> None:
    key = json.dumps(request_id)
    with _running_lock:
        entry = _running.get(key)
        if entry is None:
            # Not registered yet (the call's thread has not started it): it
            # never will. Bounded: a cancellation whose call never comes is
            # dropped first.
            while len(_cancelled) >= MAX_CANCELLED:
                _cancelled.pop(next(iter(_cancelled)))
            _cancelled[key] = None
            return
    # The check's own thread stops the group: the reading loop is never
    # held while it does.
    entry["cancel"].set()


def _listing(resolved: dict) -> dict:
    checks = [
        {"id": c.get("id"), "kind": c.get("kind"), "command": " ".join(c.get("argv") or []), "source": c.get("source")}
        for c in resolved.get("checks") or []
        if isinstance(c, dict)
    ]
    return {
        "folder": resolved.get("root"),
        "package_manager": resolved.get("package_manager"),
        "checks": checks,
        "formatters": resolved.get("formatters") or [],
        "note": "Run one with run_checks(command=<id>)." if checks else "This folder declares no check Sub Rosa knows.",
    }


def call_tool(params: dict, request_id: Any = None) -> Optional[dict]:
    if params.get("name") != TOOL_NAME:
        return _text(f"Unknown tool: {params.get('name')}", error=True)
    arguments = params.get("arguments")
    arguments = arguments if isinstance(arguments, dict) else {}
    resolved = arguments.get(RESOLVED_KEY)
    if not isinstance(resolved, dict):
        return _text(
            "run_checks works in a Code mode run of Sub Rosa: the folder's checks were not resolved for this call.",
            error=True,
        )
    if resolved.get("error"):
        return _text(str(resolved["error"]), error=True)
    command = arguments.get("command")
    if not command:
        return _text(_listing(resolved))
    check = resolved.get("selected")
    if not isinstance(check, dict):
        return _text(
            {"error": f"No detected check is called `{command}`.", **_listing(resolved)},
            error=True,
        )
    if not allowed(check.get("argv") or []):
        return _text(f"`{' '.join(map(str, check.get('argv') or []))}` is not a command detection produces.", error=True)
    try:
        timeout_s = float(arguments.get("timeout_s") or DEFAULT_TIMEOUT_S)
    except (TypeError, ValueError):
        timeout_s = DEFAULT_TIMEOUT_S
    timeout_s = max(1.0, min(timeout_s, MAX_TIMEOUT_S))
    root = str(resolved.get("root") or "")
    if not root or not os.path.isdir(root):
        return _text(f"The working folder {root!r} is not there any more.", error=True)
    apart = resolved.get("apart")
    if apart is not None and _pytest_shape(check.get("argv") or []):
        outcome = run_apart(check, root, timeout_s, apart, request_id)
    else:
        outcome = run(check, root, timeout_s, request_id)
    return None if outcome is None else _text(outcome)


def write_message(payload: dict) -> None:
    with _write_lock:
        sys.stdout.write(json.dumps(payload, ensure_ascii=False, separators=(",", ":")))
        sys.stdout.write("\n")
        sys.stdout.flush()


def read_message() -> Optional[dict]:
    while True:
        line = sys.stdin.buffer.readline()
        if line == b"":
            return None
        if line.strip():
            break
    if line.lower().startswith(b"content-length:"):
        length = int(line.split(b":", 1)[1].strip() or b"0")
        while True:
            header = sys.stdin.buffer.readline()
            if header in (b"", b"\r\n", b"\n"):
                break
        if length <= 0:
            return None
        return json.loads(sys.stdin.buffer.read(length).decode("utf-8"))
    return json.loads(line.strip().decode("utf-8"))


def response(request_id: Any, result: dict) -> dict:
    return {"jsonrpc": "2.0", "id": request_id, "result": result}


def _answer_call(request_id: Any, params: dict) -> None:
    try:
        result = call_tool(params, request_id)
    except Exception as error:  # noqa: BLE001 - a check never kills the server
        result = _text(f"run_checks failed: {error}", error=True)
    if result is not None:
        write_message(response(request_id, result))


def handle_message(message: dict) -> Optional[dict]:
    method = message.get("method")
    request_id = message.get("id")
    if method == "initialize":
        return response(
            request_id,
            {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {"listChanged": False}},
                "serverInfo": SERVER_INFO,
            },
        )
    if method == "notifications/cancelled":
        params = message.get("params")
        if isinstance(params, dict):
            cancel(params.get("requestId"))
        return None
    if method == "notifications/initialized":
        return None
    if method == "ping":
        return response(request_id, {})
    if method == "tools/list":
        return response(request_id, {"tools": [TOOL] if offered() else []})
    if method == "tools/call":
        params = message.get("params")
        # A check can take minutes: it runs on a thread, so the server keeps
        # answering the runtime's pings and cancellations meanwhile.
        threading.Thread(
            target=_answer_call,
            args=(request_id, params if isinstance(params, dict) else {}),
            daemon=True,
        ).start()
        return None
    if request_id is None:
        return None
    return {
        "jsonrpc": "2.0",
        "id": request_id,
        "error": {"code": -32601, "message": f"Unknown method: {method}"},
    }


def _on_signal(signum: int, _frame: Any) -> None:
    stop_all()
    sys.exit(128 + signum)


def main() -> None:
    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(sig, _on_signal)
    try:
        while True:
            message = read_message()
            if message is None:
                return
            reply = handle_message(message)
            if reply is not None:
                write_message(reply)
    finally:
        # The runtime went away (end of input) or stopped the server: no
        # check outlives it.
        stop_all()


if __name__ == "__main__":
    main()
