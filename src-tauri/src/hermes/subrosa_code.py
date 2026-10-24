"""Sub Rosa's code timeline plugin (ADR-0124).

Installed by the app as a Hermes user plugin (`$HERMES_HOME/plugins/
subrosa_code/`) and enabled in the `config.yaml` the app writes, beside
`subrosa_guard`. It observes; it never decides what a tool may do.

Every tool call that may change the working folder runs inside the runtime's
`tool_execution` middleware, which wraps the execution itself (the agent-loop
tools included, and each call of a parallel batch in its own worker). Around
it the plugin tells the app's code service:

- `POST /step/begin` before the call runs: the app snapshots the folder, so
  what changed before the call is not counted as the call's;
- `POST /step/end` after it returns: the app snapshots again, and what changed
  in between is the call's step. A `terminal(background=true)` call says which
  process it left running, so later writes can be attributed to it.

For a `patch`, it also recomputes which tolerant-replacement strategy the
runtime's `fuzzy_find_and_replace` will use (a pure function, called on the
file as it is before the edit) and sends it with the beginning: the runtime
computes it and drops it, and the bench and the tool row want it.

Fail open: the service's address and token come from the environment
(`SUBROSA_CODE_URL`, `SUBROSA_CODE_TOKEN`); without them, or when the service
does not answer, the call runs untracked and the runtime's log says so. A
timeline that is unavailable never blocks a tool.
"""

from __future__ import annotations

import hashlib
import json
import logging
import os
import re
import sqlite3
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Callable, Optional

logger = logging.getLogger("subrosa_code")

URL_ENV = "SUBROSA_CODE_URL"
TOKEN_ENV = "SUBROSA_CODE_TOKEN"
STATE_DB_NAME = "state.db"
MAX_LINEAGE = 16
# A snapshot is quick once the store exists; the first one of a large folder
# hashes it, which the app does when the run starts, not here.
BEGIN_TIMEOUT_S = 30.0
END_TIMEOUT_S = 30.0
# How often a failing service is said again in the log.
WARN_EVERY_S = 60.0
# The largest file the strategy is recomputed on.
MAX_STRATEGY_BYTES = 4 * 1024 * 1024
# Tools that cannot change the working folder: no step around them.
READ_ONLY_TOOLS = frozenset(
    {
        "read_file",
        "search_files",
        "todo",
        "memory",
        "session_search",
        "clarify",
        "web_search",
        "web_extract",
        "vision_analyze",
        "skills_list",
        "skill_view",
        "read_terminal",
        "process",
    }
)
# The runtime's strategy chain, from the strictest (tools/fuzzy_match.py).
STRATEGY_ORDER = (
    "exact",
    "line_trimmed",
    "whitespace_normalized",
    "indentation_flexible",
    "escape_normalized",
    "trimmed_boundary",
    "unicode_normalized",
    "block_anchor",
    "context_aware",
)
V4A_FILE = re.compile(r"^\*\*\* (?:Update|Add|Delete|Move) File: (.+?)(?: -> (.+))?\s*$", re.M)

_active: set = set()
_active_lock = threading.Lock()
_lineage_cache: dict = {}
_last_warning = 0.0
_opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def _home() -> Path:
    try:
        from hermes_constants import get_hermes_home

        return Path(get_hermes_home())
    except Exception:
        return Path(os.environ.get("HERMES_HOME") or ".")


def _warn(message: str, *args: Any) -> None:
    global _last_warning
    now = time.monotonic()
    if now - _last_warning >= WARN_EVERY_S:
        _last_warning = now
        logger.warning("subrosa_code: " + message, *args)


def _coordinates() -> Optional[tuple]:
    url = (os.environ.get(URL_ENV) or "").strip().rstrip("/")
    token = (os.environ.get(TOKEN_ENV) or "").strip()
    if not url.startswith("http://127.0.0.1:") or not token:
        return None
    return url, token


def _parent(home: Path, session_id: str) -> Optional[str]:
    path = home / STATE_DB_NAME
    if not path.exists():
        return None
    try:
        connection = sqlite3.connect(f"file:{path}?mode=ro", uri=True, timeout=2)
        try:
            row = connection.execute(
                "SELECT parent_session_id FROM sessions WHERE id = ?", (session_id,)
            ).fetchone()
        finally:
            connection.close()
    except sqlite3.Error:
        return None
    return row[0] if row and isinstance(row[0], str) and row[0] else None


def lineage(session_id: str, home: Optional[Path] = None) -> list:
    """The session's parents, nearest first: a delegated child or a session
    that compression rotated is followed by the run of the session it came
    from."""
    if not session_id:
        return []
    cached = _lineage_cache.get(session_id)
    if cached is not None:
        return cached
    home = home or _home()
    parents = []
    seen = {session_id}
    current = _parent(home, session_id)
    while current and current not in seen and len(parents) < MAX_LINEAGE:
        parents.append(current)
        seen.add(current)
        current = _parent(home, current)
    if parents:
        _lineage_cache[session_id] = parents
    return parents


def _post(path: str, body: dict, timeout: float) -> Optional[dict]:
    coordinates = _coordinates()
    if coordinates is None:
        return None
    url, token = coordinates
    request = urllib.request.Request(
        url + path,
        data=json.dumps(body).encode("utf-8"),
        method="POST",
        headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"},
    )
    try:
        with _opener.open(request, timeout=timeout) as response:
            return json.loads(response.read().decode("utf-8") or "{}")
    except urllib.error.HTTPError as error:
        _warn("the step timeline refused a step (%s); the call runs untracked", error.code)
    except Exception as error:  # noqa: BLE001 - fail open, whatever it was
        _warn("the step timeline is unavailable (%s); the call runs untracked", error)
    return None


def _working_dir() -> Path:
    raw = (os.environ.get("TERMINAL_CWD") or "").strip()
    if raw and os.path.isabs(raw) and os.path.isdir(raw):
        return Path(raw)
    return Path(os.getcwd())


def _resolve(path: str) -> Path:
    candidate = Path(os.path.expanduser(path))
    return candidate if candidate.is_absolute() else _working_dir() / candidate


def paths_of(tool_name: str, args: Any) -> list:
    """The files a call's arguments name, as given."""
    if not isinstance(args, dict):
        return []
    found = []
    if tool_name in ("write_file", "patch") and isinstance(args.get("path"), str):
        found.append(args["path"])
    patch = args.get("patch")
    if tool_name == "patch" and isinstance(patch, str):
        for match in V4A_FILE.finditer(patch):
            found.extend(name.strip() for name in match.groups() if name)
    return [str(_resolve(name)) for name in found[:64]]


def _read(path: Path) -> Optional[str]:
    try:
        if path.stat().st_size > MAX_STRATEGY_BYTES:
            return None
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        return None


def _weakest(strategies: list) -> Optional[str]:
    ranked = [s for s in strategies if s]
    if not ranked:
        return None
    return max(ranked, key=lambda s: STRATEGY_ORDER.index(s) if s in STRATEGY_ORDER else len(STRATEGY_ORDER))


def strategy_of(tool_name: str, args: Any) -> Optional[str]:
    """The strategy the runtime's tolerant replacement will use for this
    patch, on the file as it is now; the weakest one of a multi-hunk patch.
    None when it does not apply or would not match."""
    if tool_name != "patch" or not isinstance(args, dict):
        return None
    try:
        from tools.fuzzy_match import fuzzy_find_and_replace
    except Exception:
        return None
    mode = args.get("mode") or "replace"
    if mode == "replace":
        path, old = args.get("path"), args.get("old_string")
        if not isinstance(path, str) or not isinstance(old, str):
            return None
        content = _read(_resolve(path))
        if content is None:
            return None
        _, count, strategy, _ = fuzzy_find_and_replace(
            content, old, str(args.get("new_string") or ""), bool(args.get("replace_all"))
        )
        return strategy if count else None
    if mode == "patch" and isinstance(args.get("patch"), str):
        try:
            from tools.patch_parser import OperationType, parse_v4a_patch
        except Exception:
            return None
        operations, error = parse_v4a_patch(args["patch"])
        if error:
            return None
        used = []
        for operation in operations:
            if operation.operation != OperationType.UPDATE:
                continue
            content = _read(_resolve(operation.file_path))
            if content is None:
                return None
            for hunk in operation.hunks:
                search = [line.content for line in hunk.lines if line.prefix in (" ", "-")]
                replace = [line.content for line in hunk.lines if line.prefix in (" ", "+")]
                if not search or search == replace:
                    continue
                content, count, strategy, _ = fuzzy_find_and_replace(
                    content, "\n".join(search), "\n".join(replace), False
                )
                if not count:
                    return None
                used.append(strategy)
        return _weakest(used)
    return None


def digest(args: Any) -> str:
    try:
        text = json.dumps(args, sort_keys=True, default=str, ensure_ascii=False)
    except Exception:
        text = repr(args)
    return hashlib.sha256(text.encode("utf-8")).hexdigest()[:16]


def background_of(tool_name: str, args: Any, result: Any) -> Optional[dict]:
    """The process a `terminal(background=true)` call left running."""
    if tool_name != "terminal" or not isinstance(args, dict) or not args.get("background"):
        return None
    try:
        value = json.loads(result) if isinstance(result, str) else result
    except ValueError:
        return {}
    if not isinstance(value, dict):
        return {}
    pid = value.get("pid")
    process_id = value.get("session_id")
    return {
        "process_id": process_id if isinstance(process_id, str) else None,
        "pid": pid if isinstance(pid, int) and pid > 0 else None,
    }


def _execution(
    tool_name: str = "",
    args: Any = None,
    next_call: Optional[Callable] = None,
    session_id: str = "",
    tool_call_id: str = "",
    **_: Any,
) -> Any:
    if next_call is None:
        return None
    name = str(tool_name or "")
    call_id = str(tool_call_id or "")
    if name in READ_ONLY_TOOLS or not call_id or _coordinates() is None:
        return next_call(args)
    # The runtime wraps some calls twice (the agent loop, then the
    # dispatcher): only the outer frame is a step.
    with _active_lock:
        nested = call_id in _active
        if not nested:
            _active.add(call_id)
    if nested:
        return next_call(args)
    try:
        session = str(session_id or "")
        parents = lineage(session)
        strategy = None
        try:
            strategy = strategy_of(name, args)
        except Exception:  # noqa: BLE001 - a strategy is a nicety
            strategy = None
        begun = _post(
            "/step/begin",
            {
                "session_id": session,
                "lineage": parents,
                "tool_call_id": call_id,
                "tool_name": name,
                "args_digest": digest(args),
                "paths": paths_of(name, args),
                "strategy": strategy,
            },
            BEGIN_TIMEOUT_S,
        )
        tracked = bool(begun and begun.get("tracked"))
        result = None
        try:
            result = next_call(args)
            return result
        finally:
            if tracked:
                body = {"session_id": session, "lineage": parents, "tool_call_id": call_id}
                background = background_of(name, args, result)
                if background is not None:
                    body["background"] = background
                _post("/step/end", body, END_TIMEOUT_S)
    finally:
        with _active_lock:
            _active.discard(call_id)


def register(ctx) -> None:
    register_middleware = getattr(ctx, "register_middleware", None)
    if register_middleware is None:
        logger.warning("subrosa_code: this runtime has no middleware; the step timeline is off")
        return
    register_middleware("tool_execution", _execution)
    if _coordinates() is None:
        logger.warning("subrosa_code: loaded without the code service; every call runs untracked")
    else:
        logger.info("subrosa_code: loaded, steps go to the code service")
