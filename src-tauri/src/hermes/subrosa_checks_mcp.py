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
entry passes the caches and Cargo's target folder through). Standard library
only, so it runs on the runtime's own interpreter.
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
SERVER_INFO = {"name": "subrosa-checks", "version": "0.1.0"}
TOOL_NAME = "run_checks"
RESOLVED_KEY = "_subrosa_checks"
DEFAULT_TIMEOUT_S = 600
MAX_TIMEOUT_S = 1500
# What the model gets back from a long output: its beginning and its end.
HEAD_CHARS = 4000
TAIL_CHARS = 12000
UNRESOLVED = re.compile(r"^\$\{[^}]*\}$")

TOOL = {
    "name": TOOL_NAME,
    "description": (
        "The working folder's own checks (tests, lints, type checks) as Sub Rosa "
        "detected them in its package.json scripts, Makefile, Cargo, pytest or Go "
        "setup. Call it without `command` to list them with their ids; call it with "
        "a `command` id to run that check in the folder and get its exit code, its "
        "duration and its output. The person confirms each command once per folder "
        "before its first run. Use it to verify a change instead of guessing the "
        "project's commands."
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


def _text(payload: Any, error: bool = False) -> dict:
    text = payload if isinstance(payload, str) else json.dumps(payload, ensure_ascii=False, indent=1)
    return {"isError": error, "content": [{"type": "text", "text": text}]}


def _clip(output: str) -> tuple:
    """The head and the tail of a long output, and whether it was cut."""
    if len(output) <= HEAD_CHARS + TAIL_CHARS:
        return output, False
    cut = len(output) - HEAD_CHARS - TAIL_CHARS
    return (
        output[:HEAD_CHARS]
        + f"\n[... {cut} characters left out ...]\n"
        + output[-TAIL_CHARS:],
        True,
    )


def _environment() -> dict:
    """The server's environment, without a value the runtime could not fill
    in (an unset `${VAR}` of the app's entry stays literal)."""
    env = {key: value for key, value in os.environ.items() if not UNRESOLVED.match(value or "")}
    env.pop("PYTHONUNBUFFERED", None)
    return env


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


def run(check: dict, root: str, timeout_s: float) -> dict:
    """Runs one check in `root`, its whole process group stopped at the
    deadline."""
    argv = [str(part) for part in check.get("argv") or []]
    started = time.monotonic()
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
        return {"command": " ".join(argv), "exit_code": None, "error": f"could not start: {error}"}
    timed_out = False
    try:
        output, _ = process.communicate(timeout=timeout_s)
    except subprocess.TimeoutExpired:
        timed_out = True
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except OSError:
            process.kill()
        output, _ = process.communicate()
    duration = round(time.monotonic() - started, 2)
    text, truncated = _clip(output.decode("utf-8", errors="replace"))
    result = {
        "command": " ".join(argv),
        "id": check.get("id"),
        "exit_code": None if timed_out else process.returncode,
        "passed": (not timed_out) and process.returncode == 0,
        "duration_s": duration,
        "output": text,
        "truncated": truncated,
    }
    if timed_out:
        result["error"] = f"stopped after {timeout_s:g} s"
    return result


def call_tool(params: dict) -> dict:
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
    try:
        timeout_s = float(arguments.get("timeout_s") or DEFAULT_TIMEOUT_S)
    except (TypeError, ValueError):
        timeout_s = DEFAULT_TIMEOUT_S
    timeout_s = max(1.0, min(timeout_s, MAX_TIMEOUT_S))
    root = str(resolved.get("root") or "")
    if not root or not os.path.isdir(root):
        return _text(f"The working folder {root!r} is not there any more.", error=True)
    return _text(run(check, root, timeout_s))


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
        result = call_tool(params)
    except Exception as error:  # noqa: BLE001 - a check never kills the server
        result = _text(f"run_checks failed: {error}", error=True)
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
    if method in ("notifications/initialized", "notifications/cancelled"):
        return None
    if method == "ping":
        return response(request_id, {})
    if method == "tools/list":
        return response(request_id, {"tools": [TOOL]})
    if method == "tools/call":
        params = message.get("params")
        # A check can take minutes: it runs on a thread, so the server keeps
        # answering the runtime's pings meanwhile.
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


def main() -> None:
    while True:
        message = read_message()
        if message is None:
            return
        reply = handle_message(message)
        if reply is not None:
            write_message(reply)


if __name__ == "__main__":
    main()
