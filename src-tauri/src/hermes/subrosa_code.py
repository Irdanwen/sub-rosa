"""Sub Rosa's code timeline plugin (ADR-0124).

Installed by the app as a Hermes user plugin (`$HERMES_HOME/plugins/
subrosa_code/`) and enabled in the `config.yaml` the app writes, beside
`subrosa_guard`. The step timeline observes; it never decides what a tool
may do. Three gates may refuse a call, in this order, all in the plugin's
one `pre_tool_call`: the run's guards (`guards.py` beside it, lot C1.6: a
repetition, or any call once the run reached its budget), the edit veto,
the checks' gate (both described below), then the code rules (lot C3.1,
ADR-0126: what a command, a code run or a path out of the project may do
without asking, decided by the service; described at `_rules_gate`).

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

Before a `write_file` or a `patch` runs, the `pre_tool_call` hook parses
what the call would leave through the service (`POST /structure/parse`,
tree-sitter) and refuses an edit that makes a file stop parsing, with the
line, the column and the lines around the first error (lot C1.3, ADR-0125
addendum). A file that did not parse before is never refused; an unknown
language, or a service that does not answer, lets the edit through.

Fail open: without coordinates, or when the service does not answer within
its delay (30 s to begin, the turn waits on the tool anyway; 5 s to end), the
call runs untracked and the runtime's log says so. A timeline that is
unavailable never blocks a tool for longer than that.

The coordinates (the service's address and a token issued for this runtime)
come on a pipe the runtime inherits (unix; the environment carries only
its descriptor's number, `SUBROSA_CODE_COORDS_FD`), or in a file elsewhere
(its path in `SUBROSA_CODE_COORDS`). The plugin reads them when it loads,
closes the pipe or deletes the file, and keeps the token in memory:
neither the commands the agent runs nor a `ps eww` of the runtime ever see
it. The structural MCP server's ticket is dropped from the environment at
the first tool call.

Every tool is framed except an explicit list of tools verified, in the
pinned runtime's source, to write nothing in the working folder
(`UNFRAMED_TOOLS`); an MCP tool or a tool a runtime update adds is framed,
so a new writer is never missed. `delegate_task` is not framed either: its
children run in this process, through the same middleware, and each of
their calls is framed with the child's session.

An end is always sent once a beginning was (the service ignores the end of a
call it never followed), and the end of every turn is reported too
(`POST /turn/end`, from the `post_llm_call` hook), so a call whose end was
lost never holds the timeline. Each beginning names the runtime's pid: a
call of a runtime that died is closed by the app.

After a `write_file` or a `patch`, inside the call's window (so the
timeline gives the formatter's write to the call), the plugin asks the
service which formatter the project configures for the files it changed
and runs it here, in the jail, within 5 s; the result says
`formatted by <name>` or `formatter failed: ...` (ADR-0125 addendum); a
file not formatted before the edit is left as written, and a formatter
that is the repository's own code waits for the person's confirmation. A
`run_checks` call of the `subrosa_checks` MCP server gets the folder's
detected checks in its arguments (`tool_request` middleware) and goes to
the runtime's approval, keyed by the check's fingerprint (`pre_tool_call`).
"""

from __future__ import annotations

import hashlib
import json
import logging
import os
import re
import sqlite3
import sys
import threading
import types
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Callable, Optional

logger = logging.getLogger("subrosa_code")

COORDS_ENV = "SUBROSA_CODE_COORDS"
COORDS_FD_ENV = "SUBROSA_CODE_COORDS_FD"
# The structural MCP server's ticket: the server reads it when the runtime
# starts it, the agent's commands must not (`_forget_mcp_ticket`).
MCP_TICKET_ENV = ("SUBROSA_CODE_MCP_TICKET", "SUBROSA_CODE_MCP_URL")
# Variables an earlier app handed the token in; removed if present.
OLD_ENV = ("SUBROSA_CODE_URL", "SUBROSA_CODE_TOKEN")
STATE_DB_NAME = "state.db"
MAX_LINEAGE = 16
# A snapshot is quick once the store exists (the first one of a large folder
# hashes it, which the app does when the run starts, not here). Past these
# delays the call runs untracked rather than waiting on the app.
BEGIN_TIMEOUT_S = 30.0
END_TIMEOUT_S = 5.0
TURN_TIMEOUT_S = 2.0
# How often a failing service is said again in the log, reason by reason:
# three gates ask the service before a call, and the first one's warning
# must not silence why the others did not decide (the edit not checked).
WARN_EVERY_S = 60.0
# The largest file the strategy is recomputed on.
MAX_STRATEGY_BYTES = 4 * 1024 * 1024
# The tools NOT framed: verified in the pinned runtime's source (commit
# 3ef6bbd2) to write nothing in the working folder. Every other tool is
# framed, MCP tools included, so a writer this list does not know is never
# missed. `delegate_task`'s children run in this process through the same
# middleware: their own calls are framed, under the child's session.
UNFRAMED_TOOLS = frozenset(
    {
        "read_file",
        "search_files",
        "session_search",
        "clarify",
        "todo",
        "memory",
        "skills_list",
        "skill_view",
        "read_terminal",
        "web_search",
        "web_extract",
        "vision_analyze",
        "video_analyze",
        "delegate_task",
    }
)
# The fork's own MCP servers whose every tool was read and writes nothing in
# the working folder: notes and memories go to the app's database
# (`june_context`, and `june_personal`, the same script scoped to health and
# finances), the web is read (`june_web`), media and documents are saved in
# the app's gallery (`june_media`), the film bible, shots and workflows are
# the app's (`june_studio`). Their tools are named
# `mcp__<server>__<tool>` by the runtime. `june_browser` (a browser can
# download into a folder) and every other server stay framed. A test holds
# this list to the tools the scripts declare.
UNFRAMED_MCP = {
    "june_context": (
        "append_to_note",
        "create_note",
        "get_note",
        "health_summary",
        "search_calendar",
        "search_dictation_history",
        "search_meeting_notes",
        "search_past_chats",
        "search_project_files",
        "search_user_memories",
        "spending_summary",
        "transactions_search",
    ),
    "june_web": ("places_search", "web_fetch", "web_search"),
    "june_media": (
        "check_media",
        "estimate_image_refine",
        "generate_image",
        "generate_music",
        "generate_video",
        "list_media_models",
        "make_document",
    ),
    "june_studio": ("bible", "shots", "workflows"),
    # The structural tools (ADR-0125 addendum) read the folder; only
    # `structural_rewrite_apply` writes it, and it stays framed: the app
    # applies a rewrite only inside that call's step. `git_read` (lot C3.2,
    # sixth pass) reads git through the app's confined git, and writes
    # nothing.
    "subrosa_code": (
        "find_symbol",
        "git_read",
        "structural_rewrite",
        "structural_search",
        "symbols",
    ),
}
UNFRAMED_MCP["june_personal"] = UNFRAMED_MCP["june_context"]
UNFRAMED_TOOLS = UNFRAMED_TOOLS | frozenset(
    f"mcp__{server}__{tool}" for server, tools in UNFRAMED_MCP.items() for tool in tools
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
# The most files a call's paths list carries; past it the call's files are
# not all told (`paths_complete`).
MAX_CALL_PATHS = 64

_active: set = set()
_active_lock = threading.Lock()
_lineage_cache: dict = {}
_last_warning: dict = {}
_opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
# The service's coordinates, read from their file at load. They live in a
# private module of their own, not in this one: the runtime can load its
# plugins again (`discover_and_load(force=True)` executes this module anew),
# and by then the file is gone; what was read must survive that.
_STATE_MODULE = "_subrosa_code_state"
_state = sys.modules.get(_STATE_MODULE)
if _state is None:
    _state = types.ModuleType(_STATE_MODULE)
    _state.service = {}
    sys.modules[_STATE_MODULE] = _state
_service: dict = _state.service


def _read_descriptor(number: str) -> Optional[dict]:
    """The coordinates the app wrote into a pipe this runtime inherited:
    read to its end, then closed, so no command started later holds it."""
    try:
        fd = int(number)
    except ValueError:
        return None
    chunks = []
    try:
        # One line: read to its end (or the pipe's), at most 64 KiB.
        while sum(len(chunk) for chunk in chunks) < 65536:
            chunk = os.read(fd, 4096)
            if not chunk:
                break
            chunks.append(chunk)
            if b"\n" in chunk:
                break
    except OSError:
        return None
    finally:
        try:
            os.close(fd)
        except OSError:
            pass
    try:
        value = json.loads(b"".join(chunks).split(b"\n", 1)[0].decode("utf-8"))
    except ValueError:
        return None
    return value if isinstance(value, dict) else None


def _take_coordinates() -> None:
    """Reads this runtime's coordinates (an inherited pipe on unix, a file
    elsewhere), closes or deletes what carried them, and drops their trace
    from the environment; the token stays in memory only."""
    for name in OLD_ENV:
        os.environ.pop(name, None)
    number = os.environ.pop(COORDS_FD_ENV, None)
    if number:
        value = _read_descriptor(number)
        if value is not None:
            _service["url"] = str(value.get("url") or "").strip().rstrip("/")
            _service["token"] = str(value.get("token") or "").strip()
    path = os.environ.pop(COORDS_ENV, None)
    if not path:
        return
    try:
        with open(path, "r", encoding="utf-8") as handle:
            value = json.load(handle)
    except (OSError, ValueError):
        value = None
    try:
        os.unlink(path)
    except OSError:
        pass
    if isinstance(value, dict):
        _service["url"] = str(value.get("url") or "").strip().rstrip("/")
        _service["token"] = str(value.get("token") or "").strip()


_take_coordinates()


def _home() -> Path:
    try:
        from hermes_constants import get_hermes_home

        return Path(get_hermes_home())
    except Exception:
        return Path(os.environ.get("HERMES_HOME") or ".")


def _warn(message: str, *args: Any) -> None:
    now = time.monotonic()
    last = _last_warning.get(message)
    if last is None or now - last >= WARN_EVERY_S:
        if last is None and len(_last_warning) >= 64:
            _last_warning.clear()
        _last_warning[message] = now
        logger.warning("subrosa_code: " + message, *args)


def _coordinates() -> Optional[tuple]:
    _take_coordinates()
    url = _service.get("url") or ""
    token = _service.get("token") or ""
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


def _patch_targets(patch: str) -> Optional[list]:
    """The files a V4A patch touches, read by the runtime's own parser
    (`tools.patch_parser.parse_v4a_patch`, the one `patch_v4a` applies it
    with): no second reader of the format here. None when it cannot be told
    (the parser missing, failing, or reporting an error)."""
    try:
        from tools.patch_parser import parse_v4a_patch
    except Exception:
        return None
    try:
        operations, error = parse_v4a_patch(patch)
    except Exception:
        return None
    if error:
        return None
    names = []
    for operation in operations:
        for name in (getattr(operation, "file_path", None), getattr(operation, "new_path", None)):
            if isinstance(name, str) and name.strip():
                names.append(name.strip())
    return names


def paths_complete(tool_name: str, args: Any) -> tuple:
    """The files a call's arguments name, resolved, and whether that is all
    of them: a patch whose files the runtime's parser cannot tell, one that
    names none, or more than `MAX_CALL_PATHS` files, is not."""
    if not isinstance(args, dict):
        return [], True
    found = []
    complete = True
    if tool_name in ("write_file", "patch") and isinstance(args.get("path"), str):
        found.append(args["path"])
    patch = args.get("patch")
    if tool_name == "patch" and isinstance(patch, str) and patch.strip():
        targets = _patch_targets(patch)
        if targets is None or not targets:
            complete = False
        else:
            found.extend(targets)
    if len(found) > MAX_CALL_PATHS:
        complete = False
    return [str(_resolve(name)) for name in found[:MAX_CALL_PATHS]], complete


def paths_of(tool_name: str, args: Any) -> list:
    """The files a call's arguments name, resolved (`paths_complete`)."""
    return paths_complete(tool_name, args)[0]


_UTF8_BOM = "\ufeff"


def _strip_bom(text: str) -> str:
    try:
        from tools.file_operations import _strip_bom as hermes_strip_bom

        return hermes_strip_bom(text)[0]
    except Exception:
        return text[len(_UTF8_BOM):] if text.startswith(_UTF8_BOM) else text


def _strip_fence_leaks(text: str) -> str:
    try:
        from tools.file_operations import _strip_terminal_fence_leaks

        return _strip_terminal_fence_leaks(text)
    except Exception:
        return text


def _read(path: Path, raw: bool = False) -> Optional[str]:
    """The file as the runtime reads it before an edit: its bytes decoded the
    way its terminal backend decodes `cat` (UTF-8, errors replaced, no line
    ending translated), one leading BOM stripped. `raw` is the V4A reader
    (`read_file_raw`), which also drops terminal fence leaks and refuses a
    binary file."""
    try:
        if path.stat().st_size > MAX_STRATEGY_BYTES:
            return None
        data = path.read_bytes()
    except OSError:
        return None
    text = data.decode("utf-8", errors="replace")
    if raw:
        if _unreadable(path, text[:1000]):
            return None
        text = _strip_fence_leaks(text)
    return _strip_bom(text)


def _unreadable(path: Path, sample: str) -> bool:
    """An image or a binary file, which `read_file_raw` does not read."""
    try:
        from tools.file_operations import ShellFileOperations

        return bool(
            ShellFileOperations._is_image(None, str(path))
            or ShellFileOperations._is_likely_binary(None, str(path), sample)
        )
    except Exception:
        if not sample:
            return False
        non_printable = sum(1 for c in sample if ord(c) < 32 and c not in "\n\r\t")
        return non_printable / len(sample) > 0.30


def _weakest(strategies: list) -> Optional[str]:
    ranked = [s for s in strategies if s]
    if not ranked:
        return None
    return max(ranked, key=lambda s: STRATEGY_ORDER.index(s) if s in STRATEGY_ORDER else len(STRATEGY_ORDER))


def _replace_strategy(args: dict, fuzzy: Callable) -> Optional[str]:
    """`patch` in replace mode (`file_operations.patch_replace`)."""
    path, old = args.get("path"), args.get("old_string")
    if not isinstance(path, str) or not isinstance(old, str):
        return None
    content = _read(_resolve(path))
    if content is None:
        return None
    _, count, strategy, error = fuzzy(
        content, old, str(args.get("new_string") or ""), bool(args.get("replace_all"))
    )
    return None if error or not count else strategy


def _lines(hunk, prefixes: tuple) -> list:
    return [line.content for line in hunk.lines if line.prefix in prefixes]


def _v4a_strategy(patch: str, fuzzy: Callable) -> Optional[str]:
    """`patch` in patch mode: the runtime validates every operation first,
    then applies them in order (`patch_parser.apply_v4a_operations`); the
    strategies are those of the apply phase, the weakest one reported."""
    simulated = _v4a_simulate(patch, fuzzy)
    return None if simulated is None else _weakest(simulated[1])


def _v4a_simulate(patch: str, fuzzy: Callable) -> Optional[tuple]:
    """What a V4A patch would leave, without writing: the content of every
    file it touches by resolved path (None for a file it deletes or moves
    away), the strategies of its apply phase, and the source of each file it
    moves. None when the runtime would refuse the patch."""
    try:
        from tools.patch_parser import OperationType, _count_occurrences, parse_v4a_patch
    except Exception:
        return None
    operations, error = parse_v4a_patch(patch)
    if error:
        return None
    # What the earlier operations of the patch left, by path.
    overlay: dict = {}
    origins: dict = {}

    def current(path: str) -> Optional[str]:
        key = str(_resolve(path))
        if key in overlay:
            return overlay[key]
        return _read(_resolve(path), raw=True)

    # Validation (`_validate_operations`): a hunk that does not match
    # rejects the whole patch, which then has no strategy.
    changes = 0
    for operation in operations:
        if operation.operation != OperationType.UPDATE:
            changes += 1
            if operation.operation == OperationType.DELETE and current(operation.file_path) is None:
                return None
            if operation.operation == OperationType.MOVE and (
                not operation.new_path
                or current(operation.file_path) is None
                or current(operation.new_path) is not None
            ):
                return None
            continue
        simulated = current(operation.file_path)
        if simulated is None:
            return None
        for hunk in operation.hunks:
            search = _lines(hunk, (" ", "-"))
            if not _lines(hunk, ("-",)) and not _lines(hunk, ("+",)):
                continue
            changes += 1
            if not search:
                if hunk.context_hint and _count_occurrences(simulated, hunk.context_hint) != 1:
                    return None
                continue
            new, count, _, _ = fuzzy(simulated, "\n".join(search), "\n".join(_lines(hunk, (" ", "+"))), False)
            if not count:
                return None
            simulated = new
    if changes == 0:
        return None
    # Apply (`_apply_update` and friends), in order.
    used = []
    for operation in operations:
        key = str(_resolve(operation.file_path))
        if operation.operation == OperationType.ADD:
            overlay[key] = "\n".join(line.content for h in operation.hunks for line in h.lines if line.prefix == "+")
            continue
        if operation.operation == OperationType.DELETE:
            overlay[key] = None
            continue
        if operation.operation == OperationType.MOVE:
            if operation.new_path:
                overlay[str(_resolve(operation.new_path))] = current(operation.file_path)
                origins[str(_resolve(operation.new_path))] = key
            overlay[key] = None
            continue
        content = current(operation.file_path)
        if content is None:
            return None
        for hunk in operation.hunks:
            search = _lines(hunk, (" ", "-"))
            replace = _lines(hunk, (" ", "+"))
            if search and search == replace:
                continue
            if search:
                pattern, replacement = "\n".join(search), "\n".join(replace)
                new, count, strategy, error = fuzzy(content, pattern, replacement, False)
                if error and count == 0 and hunk.context_hint:
                    position = new.find(hunk.context_hint)
                    if position != -1:
                        start, end = max(0, position - 500), min(len(new), position + 2000)
                        window, count, strategy, error = fuzzy(new[start:end], pattern, replacement, False)
                        if count > 0:
                            new = new[:start] + window + new[end:]
                            error = None
                if error:
                    return None
                content = new
                used.append(strategy)
            else:
                insert = "\n".join(replace)
                if hunk.context_hint:
                    occurrences = _count_occurrences(content, hunk.context_hint)
                    if occurrences == 0:
                        content = content.rstrip("\n") + "\n" + insert + "\n"
                    elif occurrences > 1:
                        return None
                    else:
                        position = content.find(hunk.context_hint)
                        eol = content.find("\n", position)
                        if eol != -1:
                            content = content[: eol + 1] + insert + "\n" + content[eol + 1 :]
                        else:
                            content = content + "\n" + insert
                else:
                    content = content.rstrip("\n") + "\n" + insert + "\n"
        overlay[key] = content
    return overlay, used, origins


def strategy_of(tool_name: str, args: Any) -> Optional[str]:
    """The strategy the runtime's tolerant replacement will use for this
    patch, on the files as they are now; the weakest one of a multi-hunk
    patch. None when it does not apply or would not match. It follows the
    runtime's own reading and order (tested against it on a corpus)."""
    if tool_name != "patch" or not isinstance(args, dict):
        return None
    try:
        from tools.fuzzy_match import fuzzy_find_and_replace
    except Exception:
        return None
    mode = args.get("mode") or "replace"
    if mode == "replace":
        return _replace_strategy(args, fuzzy_find_and_replace)
    if mode == "patch" and isinstance(args.get("patch"), str):
        return _v4a_strategy(args["patch"], fuzzy_find_and_replace)
    return None


# The edit veto (lot C1.3, ADR-0125 addendum): before a `write_file` or a
# `patch` runs, the content it would leave is parsed by the code service
# (tree-sitter); an edit that makes a file of a known language stop parsing
# is refused with the first error. A file that did not parse before is never
# refused, a language the service does not know always passes, and so does
# every edit when the service does not answer (fail open, said in the log).
VETO_TOOLS = frozenset({"write_file", "patch"})
VETO_TIMEOUT_S = 5.0
# Past this size a file is not checked.
MAX_VETO_BYTES = 1_000_000
# New files refused once, by (session, path, content digest): the same
# edit sent again is written (a new file gives no proof that the grammar
# knows its code; a file that parsed before does).
_refused_new: dict = {}
_refused_lock = threading.Lock()
MAX_REFUSED_NEW = 256


def _ending(before: Optional[str], after: str, always: bool) -> str:
    """`after` with the line endings the runtime writes: the file's own
    after a replacement (`patch_replace`), Windows ones kept on a file that
    had them (`write_file`, which a V4A patch goes through too)."""
    if before is None:
        return after
    try:
        from tools.file_operations import _detect_line_ending, _normalize_line_endings
    except Exception:
        return after
    ending = _detect_line_ending(before)
    if ending and (always or ending == "\r\n"):
        return _normalize_line_endings(after, ending)
    return after


def edits_of(tool_name: str, args: Any) -> Optional[list]:
    """The files a `write_file` or `patch` call would leave, as
    `(path, before, after)`: `before` is None for a file that does not exist
    yet. None when it cannot be known (the runtime will refuse the call
    itself, or a file is unreadable): the call is then not checked."""
    if not isinstance(args, dict):
        return None
    if tool_name == "write_file":
        path, content = args.get("path"), args.get("content")
        if not isinstance(path, str) or not isinstance(content, str):
            return None
        target = _resolve(path)
        if not target.exists():
            return [(str(target), None, content)]
        before = _read(target)
        return None if before is None else [(str(target), before, _ending(before, content, False))]
    if tool_name != "patch":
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
        target = _resolve(path)
        before = _read(target)
        if before is None:
            return None
        after, count, _, error = fuzzy_find_and_replace(
            before, old, str(args.get("new_string") or ""), bool(args.get("replace_all"))
        )
        return None if error or not count else [(str(target), before, _ending(before, after, True))]
    if mode != "patch" or not isinstance(args.get("patch"), str):
        return None
    simulated = _v4a_simulate(args["patch"], fuzzy_find_and_replace)
    if simulated is None:
        return None
    overlay, _, origins = simulated
    edits = []
    for key, after in overlay.items():
        if after is None:
            continue
        source = Path(origins.get(key, key))
        before = None
        if source.exists():
            before = _read(source, raw=True)
            if before is None:
                # An existing file the runtime does not read as text (binary,
                # too large): not checked, and never taken for a new file.
                return None
        edits.append((key, before, _ending(before, after, False)))
    return edits


def _shown(path: str) -> str:
    try:
        return os.path.relpath(path, _working_dir())
    except ValueError:
        return path


def veto_message(path: str, verdict: dict, new_file: bool) -> str:
    error = verdict.get("error") or {}
    language = verdict.get("language") or "code"
    where = f"line {error.get('line', '?')}, column {error.get('column', '?')}"
    if error.get("kind") == "missing" and error.get("expected"):
        where += f" (expected `{error['expected']}`)"
    if new_file:
        head = f"Refused: the new file {_shown(path)} does not parse as {language}."
        tail = (
            "Nothing was written. Fix the code and send the edit again. If you are "
            "sure it is valid and the parser is wrong, send the identical edit again "
            "and it will be written."
        )
    else:
        head = (
            f"Refused: this edit would leave {_shown(path)} unable to parse as "
            f"{language} (it parsed before)."
        )
        tail = "Nothing was written. Fix the edit and send it again."
    excerpt = str(error.get("excerpt") or "").rstrip("\n")
    return f"{head} First error at {where}:\n{excerpt}\n{tail}"


def _veto(tool_name: str = "", args: Any = None, session_id: str = "", **_: Any) -> Optional[dict]:
    """`pre_tool_call`: refuses an edit that breaks a file's syntax."""
    _forget_mcp_ticket()
    name = str(tool_name or "")
    if name not in VETO_TOOLS or _coordinates() is None:
        return None
    try:
        edits = edits_of(name, args)
    except Exception:  # noqa: BLE001 - a check that fails lets the edit through
        edits = None
    if not edits:
        return None
    files = [
        {"path": path, "before": before, "after": after}
        for path, before, after in edits
        if len(after) <= MAX_VETO_BYTES and (before is None or len(before) <= MAX_VETO_BYTES)
    ]
    if not files:
        return None
    answer = _ask(
        "/structure/parse",
        {"files": files},
        VETO_TIMEOUT_S,
        "the edit check is unavailable (%s); the edit is not checked",
    )
    verdicts = answer.get("files") if isinstance(answer, dict) else None
    if not isinstance(verdicts, list):
        return None
    for edit, verdict in zip(files, verdicts):
        if not isinstance(verdict, dict) or not verdict.get("veto"):
            continue
        new_file = edit["before"] is None
        if new_file:
            key = (str(session_id or ""), edit["path"], hashlib.sha256(edit["after"].encode("utf-8")).hexdigest())
            with _refused_lock:
                if key in _refused_new:
                    _refused_new.pop(key, None)
                    logger.info("subrosa_code: a new file refused once was sent again unchanged; it is written")
                    continue
                if len(_refused_new) >= MAX_REFUSED_NEW:
                    _refused_new.pop(next(iter(_refused_new)))
                _refused_new[key] = True
        return {"action": "block", "message": veto_message(edit["path"], verdict, new_file)}
    return None


# The structural rewrite's one writing tool: its step is opened for the
# rewrite its arguments name, and the app applies that rewrite only inside
# it (ADR-0125 addendum).
APPLY_TOOL = "mcp__subrosa_code__structural_rewrite_apply"


def rewrite_id_of(tool_name: str, args: Any) -> Optional[str]:
    """The preview a `structural_rewrite_apply` call applies."""
    if tool_name != APPLY_TOOL or not isinstance(args, dict):
        return None
    value = args.get("id")
    return value if isinstance(value, str) and value else None


def apply_refusal(tool_name: str, began: Optional[dict]) -> Optional[str]:
    """Why a `structural_rewrite_apply` call is not run, when its step could
    not be opened: the app did not answer its beginning in time, or the
    session is not one a code run follows."""
    if tool_name != APPLY_TOOL:
        return None
    if not isinstance(began, dict):
        return (
            "The app did not answer the start of this step in time, so the rewrite "
            "was not applied (it would not have been recorded or reviewed). Send "
            "structural_rewrite_apply again with the same id."
        )
    if began.get("tracked") is not True and began.get("reason") == "another runtime":
        return (
            "The code run of this folder is served by another runtime of the app, so "
            "this one cannot record the step; the rewrite was not applied. Make the "
            "change from the conversation that runs it, or with patch."
        )
    if began.get("tracked") is not True and began.get("reason") == "too many calls":
        return (
            "Too many tool calls are running at once in this run for the app to "
            "record another, so the rewrite was not applied. Wait for some to end, "
            "then send structural_rewrite_apply again with the same id."
        )
    if began.get("tracked") is not True:
        return (
            "A rewrite is applied only in Code mode, where the step is recorded and "
            "reviewed. Make the change with patch instead."
        )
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


def _forget_mcp_ticket() -> None:
    """Drops the structural MCP server's ticket from this runtime's
    environment once a tool runs: the server took it when the runtime
    started it, and a command the agent runs must not find it. (A server
    the runtime starts again later has no ticket, and no tools.)"""
    for name in MCP_TICKET_ENV:
        os.environ.pop(name, None)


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
    _forget_mcp_ticket()
    name = str(tool_name or "")
    call_id = str(tool_call_id or "")
    if name in UNFRAMED_TOOLS or not call_id or _coordinates() is None:
        return next_call(args)
    # The runtime wraps some calls twice (the agent loop, then the
    # dispatcher): only the outer frame is a step.
    with _active_lock:
        nested = call_id in _active
        if not nested:
            _active.add(call_id)
    if nested:
        # The innermost frame of a call wrapped twice: the one that formats.
        return _after_edit(name, args, call_id, str(session_id or ""), next_call(args))
    try:
        session = str(session_id or "")
        parents = lineage(session)
        strategy = None
        try:
            strategy = strategy_of(name, args)
        except Exception:  # noqa: BLE001 - a strategy is a nicety
            strategy = None
        began = _post(
            "/step/begin",
            {
                "session_id": session,
                "lineage": parents,
                "tool_call_id": call_id,
                "tool_name": name,
                "args_digest": digest(args),
                "paths": paths_of(name, args),
                "strategy": strategy,
                "runtime_pid": os.getpid(),
                "rewrite_id": rewrite_id_of(name, args),
            },
            BEGIN_TIMEOUT_S,
        )
        # What the edit's files were, so the formatter touches only a file
        # that was already formatted (or is new).
        _remember_before(name, args, call_id)
        result = None
        try:
            refusal = apply_refusal(name, began)
            if refusal is not None:
                # Said here, with its real cause: the service would only
                # find no open step for this rewrite.
                result = json.dumps({"error": refusal})
                return result
            result = next_call(args)
            # Formatted inside the call's window, before its end: the
            # formatter's write is the call's (and before the runtime's
            # `transform_tool_result`, which runs after the end of a call
            # wrapped once).
            result = _after_edit(name, args, call_id, session, result)
            _note_confirmation(call_id, result)
            try:
                result = after_tool_hooks(name, args, session, result)
            except Exception as error:  # noqa: BLE001 - said to the model
                _warn("the project's hooks failed after a call (%s)", error)
                if isinstance(result, str):
                    result += "\n\n" + HOOK_PREFIX + "Sub Rosa could not check what they say of this call."
            return result
        finally:
            # Always: a beginning that timed out here may still have been
            # recorded there, and an end the app never followed is ignored.
            body = {
                "session_id": session,
                "lineage": parents,
                "tool_call_id": call_id,
                "tool_name": name,
            }
            background = background_of(name, args, result)
            if background is not None:
                body["background"] = background
            _post("/step/end", body, END_TIMEOUT_S)
    finally:
        with _active_lock:
            _active.discard(call_id)
            _formatted.discard(call_id)
            _before.pop(call_id, None)
            _awaiting.pop(call_id, None)


def _turn_ended(session_id: str = "", **_: Any) -> None:
    """A turn's tool loop is over: none of its calls still runs."""
    session = str(session_id or "")
    if not session or _coordinates() is None:
        return
    _post("/turn/end", {"session_id": session, "lineage": lineage(session)}, TURN_TIMEOUT_S)
    try:
        _stop_at_end(session)
    except Exception as error:  # noqa: BLE001 - said at the next turn
        _warn("the project's Stop hooks failed (%s)", error)
        with _hooks_lock:
            _carried[session] = HOOK_PREFIX + "Sub Rosa could not run them at the end of the last turn."


GUARDS_FILE = "guards.py"


def _load_guards():
    """The run's guards (`guards.py` beside this file, lot C1.6), loaded by
    path: the runtime imports this plugin as a package, a test as a file."""
    try:
        import importlib.util

        path = Path(__file__).with_name(GUARDS_FILE)
        spec = importlib.util.spec_from_file_location("_subrosa_code_guards", path)
        if spec is None or spec.loader is None:
            return None
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module
    except Exception as error:  # noqa: BLE001 - the timeline works without them
        logger.warning("subrosa_code: the run's guards did not load (%s)", error)
        return None


# ---------------------------------------------------------------------------
# The formatter after an edit (C1.3) and the project's checks (C1.5).
#
# The app's code service says what the run's folder declares (it reads the
# folder's files and runs nothing); everything that runs a project program
# runs here, in the runtime's jail: the formatter in this process, a check
# in the `subrosa_checks` MCP server, a child of it.
# ---------------------------------------------------------------------------

FORMATTED_TOOLS = ("write_file", "patch")
# Everything the formatting of one call may take: the question to the
# service, the formatter on the file as it was, then as it is.
FORMAT_BUDGET_S = 5.0
FORMAT_ASK_TIMEOUT_S = 2.0
CHECKS_ASK_TIMEOUT_S = 5.0
# Kept back from the budget to stop a formatter that outlives it, and how
# long a killed one is waited for: the call never passes FORMAT_BUDGET_S.
KILL_RESERVE_S = 0.3
KILL_WAIT_S = 0.2
# The run_checks tool, under its own server or under `subrosa_code` once the
# two MCP servers are one. The pinned runtime names it
# `mcp__<server>__<tool>` (measured); one underscore is accepted too.
CHECKS_TOOL = re.compile(r"mcp_{1,2}subrosa_(?:checks|code)_{1,2}run_checks")
CHECKS_KEY = "_subrosa_checks"
CHECK_RULE = "subrosa_checks:"
FORMAT_RULE = "subrosa_format:"
# The description the runtime shows with an approval: a code the app
# translates (`src/lib/code/check-approval.ts`), followed by its details.
APPROVAL_CODE = "subrosa-check-approval "
MAX_RESOLVED = 64
MAX_PENDING = 16
# A stderr line that means the program is a proxy for a missing component
# (rustup without rustfmt): not run, rather than failed.
NOT_INSTALLED = re.compile(r"is not installed")

# The calls whose result a frame already formatted (the innermost frame of
# a call the runtime wraps twice formats; the outer one sees it done).
_formatted: set = set()
# The edited files as they were before the call, by call (None: new).
_before: dict = {}
# What the request middleware resolved, by call: the gate compares the
# call's arguments with it, so a model cannot hand the server a command.
_resolved: dict = {}
# Calls of a project formatter's run_checks entry the person approved, by
# call: once the call ran, its fingerprint is confirmed.
_awaiting: dict = {}
_confirmed_formats: set = set()
# By session: files whose project formatter waits for the person, so that
# run_checks lists its entry.
_pending_format: dict = {}
# Checks the gate sent to the person, by call: if the call comes back
# blocked, the person (or the absence of anyone) refused it.
_asked: dict = {}
# By session: the command lines of the checks the person refused. A
# terminal command that runs one of them is blocked: a refusal is kept.
_refused: dict = {}
MAX_REFUSED = 64
PACKAGE_MANAGERS = ("pnpm", "npm", "yarn", "bun")


def _ask(path: str, body: dict, timeout: float, warning: Optional[str] = None) -> Optional[dict]:
    """A question to the code service that is not about the timeline (the
    edit veto, the checks, the formatter); None when it does not answer,
    and whoever asked fails open. `warning` is what the log says then, with
    the error."""
    coordinates = _coordinates()
    if coordinates is None or timeout <= 0:
        return None
    url, token = coordinates
    try:
        request = urllib.request.Request(
            url + path,
            data=json.dumps(body, ensure_ascii=False).encode("utf-8"),
            method="POST",
            headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"},
        )
        with _opener.open(request, timeout=timeout) as response:
            value = json.loads(response.read().decode("utf-8") or "{}")
    except Exception as error:  # noqa: BLE001 - a nicety never breaks a call
        if warning:
            _warn(warning, error)
        else:
            _warn("the code service did not answer %s (%s)", path, error)
        return None
    return value if isinstance(value, dict) else None


def _real(path: str) -> str:
    return os.path.realpath(path)


def _remember_before(name: str, args: Any, call_id: str) -> None:
    """The edit's files as they are before it runs (None for a file it
    creates); a file too large to format is not remembered."""
    if name not in FORMATTED_TOOLS or not call_id:
        return
    files = {}
    for path in paths_of(name, args):
        key = _real(path)
        try:
            if not os.path.lexists(key):
                files[key] = None
            elif os.path.isfile(key) and os.path.getsize(key) <= MAX_STRATEGY_BYTES:
                with open(key, "rb") as handle:
                    files[key] = handle.read()
        except OSError:
            continue
    with _active_lock:
        _before[call_id] = files


def _run_env() -> dict:
    """The environment a terminal command of the runtime gets: the
    runtime's, without the secrets Hermes keeps from its children."""
    try:
        from tools.environments.local import _sanitize_subprocess_env

        return _sanitize_subprocess_env(dict(os.environ))
    except Exception:
        return {
            key: value
            for key, value in os.environ.items()
            if not re.search(r"TOKEN|SECRET|PASSWORD|API_KEY|COORDS", key, re.I)
        }


def _program(name: str, env: dict) -> Optional[str]:
    if os.path.isabs(name):
        return name if os.access(name, os.X_OK) else None
    import shutil

    return shutil.which(name, path=env.get("PATH"))


def _first_line(data: bytes) -> str:
    """The line that says what went wrong: the first one marked as an error
    (biome's `×`, an `error`), else the first one."""
    lines = [
        re.sub(r"\x1b\[[0-9;]*m", "", line).strip()
        for line in data.decode("utf-8", errors="replace").splitlines()
    ]
    lines = [line for line in lines if line]
    for line in lines:
        if line.startswith("×") or line.lower().startswith("error"):
            return line.lstrip("× ").strip()[:200]
    return lines[0][:200] if lines else ""


def _format_bytes(argv: list, cwd: str, env: dict, data: bytes, deadline: float) -> tuple:
    """The formatter on `data` (standard input to standard output), within
    the deadline. Returns (`ok`, text), (`timeout`, ''), (`missing`,
    reason) or (`error`, reason)."""
    import signal
    import subprocess

    remaining = deadline - time.monotonic() - KILL_RESERVE_S
    if remaining <= 0.05:
        return "timeout", ""
    try:
        process = subprocess.Popen(
            argv,
            cwd=cwd,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            start_new_session=True,
        )
    except OSError as error:
        return "missing", f"could not start ({error})"
    try:
        out, err = process.communicate(input=data, timeout=remaining)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except OSError:
            process.kill()
        try:
            process.communicate(timeout=KILL_WAIT_S)
        except Exception:  # noqa: BLE001 - it was killed; never wait longer
            pass
        return "timeout", ""
    if process.returncode != 0:
        reason = _first_line(err + b"\n" + out) or f"exit code {process.returncode}"
        return ("missing" if NOT_INSTALLED.search(reason) else "error"), reason
    return "ok", out


_MISSING = object()


def run_formatter(plan: dict, before: Any, deadline: float) -> tuple:
    """Runs one formatter plan on its file. `before` is the file before the
    edit (None: the edit created it). Returns (status, detail, changed):
    `ok`; `untouched` (the file was not formatted with it before the edit:
    the edit stays as written, so nothing beyond it is reformatted);
    `failed`; `missing` (not installed: not reported)."""
    env = _run_env()
    argv = [str(part) for part in plan.get("argv") or []]
    path = Path(str(plan.get("path") or ""))
    name = str(plan.get("formatter") or (argv[0] if argv else "formatter"))
    cwd = str(plan.get("cwd") or path.parent)
    program = _program(argv[0], env) if argv else None
    if program is None:
        return "missing", f"{name} is not installed", False
    argv = [program] + argv[1:]
    if before is _MISSING:
        return "untouched", f"{name} left the file as written: its content before the edit is unknown", False
    try:
        current = path.read_bytes()
    except OSError as error:
        return "failed", f"{name}: the file could not be read ({error})", False
    if before is not None:
        status, out = _format_bytes(argv, cwd, env, before, deadline)
        if status == "missing":
            return "missing", out, False
        if status == "timeout":
            return "failed", f"{name} took longer than {FORMAT_BUDGET_S:g} s", False
        if status != "ok" or out != before:
            return (
                "untouched",
                f"{name} left the file as written: it was not formatted with {name} before this edit",
                False,
            )
    status, out = _format_bytes(argv, cwd, env, current, deadline)
    if status == "missing":
        return "missing", out, False
    if status == "timeout":
        return "failed", f"{name} took longer than {FORMAT_BUDGET_S:g} s", False
    if status == "error":
        return "failed", f"{name}: {out}", False
    if not out or out == current:
        return "ok", name, False
    try:
        # The file the edit wrote, its text replaced in place (mode kept).
        with open(path, "r+b") as handle:
            handle.write(out)
            handle.truncate()
    except OSError as error:
        return "failed", f"{name}: the file could not be written ({error})", False
    return "ok", name, True


def _edited_paths(name: str, args: Any, value: dict) -> list:
    found = list(paths_of(name, args))
    for key in ("files_modified", "files_created"):
        for item in value.get(key) or []:
            if isinstance(item, str) and item:
                found.append(str(_resolve(item)))
    unique = []
    for item in found:
        real = _real(item)
        if real not in unique and os.path.isfile(real):
            unique.append(real)
    return unique[:32]


def _format_confirmed(plan: dict) -> bool:
    """The person confirmed this project formatter: for good, in the app's
    own registry (the service marks the plan `confirmed`), or through its
    run_checks entry in this runtime. Never from the runtime's allowlist,
    which a run could write."""
    if plan.get("confirmed") is True:
        return True
    fingerprint = str(plan.get("fingerprint") or "")
    with _active_lock:
        return bool(fingerprint) and fingerprint in _confirmed_formats


def _remember_pending(session: str, path: str) -> None:
    with _active_lock:
        pending = _pending_format.setdefault(session, [])
        if path not in pending:
            pending.append(path)
        del pending[:-MAX_PENDING]


def format_after_edit(name: str, args: Any, session: str, call_id: str, result: Any) -> Any:
    """Formats the files a successful write_file or patch changed, with the
    formatter the project configures, and says so in the result (`format`,
    `formatter`, `formatter_error`). A file is formatted only when it is new
    or was already formatted with that formatter, so an edit never brings a
    reformatting of the whole file with it. A project formatter (its program
    or its configuration is the repository's code) waits for the person's
    confirmation through run_checks. Everything, the question to the service
    included, fits in FORMAT_BUDGET_S; anything that goes wrong leaves the
    edit as it was written."""
    deadline = time.monotonic() + FORMAT_BUDGET_S
    if not isinstance(result, str):
        return result
    try:
        value = json.loads(result)
    except ValueError:
        return result
    if not isinstance(value, dict) or value.get("error") or value.get("success") is False:
        return result
    with _active_lock:
        before = dict(_before.get(call_id) or {})
    paths = _edited_paths(name, args, value)
    if not paths:
        return result
    answer = _ask(
        "/checks/format",
        {"session_id": session, "lineage": lineage(session), "paths": paths},
        min(FORMAT_ASK_TIMEOUT_S, deadline - time.monotonic()),
    )
    plans = answer.get("formatters") if isinstance(answer, dict) else None
    if not isinstance(plans, list) or not plans:
        return result
    ran, errors, untouched, waiting, changed = [], [], [], [], False
    for plan in plans:
        if not isinstance(plan, dict):
            continue
        label = str(plan.get("formatter") or "")
        path = _real(str(plan.get("path") or ""))
        if plan.get("trust") == "project" and not _format_confirmed(plan):
            _remember_pending(session, path)
            note = f'formatter {label} (project code) not run until you confirm it: run_checks("{plan.get("check_id")}")'
            if note not in waiting:
                waiting.append(note)
            continue
        status, detail, moved = run_formatter(plan, before.get(path, _MISSING), deadline)
        if status == "missing":
            logger.info("subrosa_code: %s; the edit is left as written", detail)
        elif status == "untouched":
            if detail not in untouched:
                untouched.append(detail)
        elif status == "failed":
            errors.append(detail)
        elif label not in ran:
            ran.append(label)
        changed = changed or moved
    notes = []
    if ran:
        value["formatter"] = ", ".join(ran)
        note = "formatted by " + ", ".join(ran)
        if changed:
            note += "; the file changed, read it again before patching it"
        notes.append(note)
    if errors:
        failed = [e.split(":", 1)[0].split(" ", 1)[0] for e in errors]
        value.setdefault("formatter", ", ".join(dict.fromkeys(failed)))
        value["formatter_error"] = "; ".join(errors)
        notes.append("formatter failed: " + "; ".join(errors))
    notes.extend(untouched)
    notes.extend(waiting)
    if not notes:
        return result
    value["format"] = "; ".join(notes)
    return json.dumps(value, ensure_ascii=False)


def _after_edit(name: str, args: Any, call_id: str, session: str, result: Any) -> Any:
    """The first frame of a call to return formats its edit, once."""
    if name not in FORMATTED_TOOLS or not call_id or not session:
        return result
    with _active_lock:
        if call_id in _formatted:
            return result
        _formatted.add(call_id)
    try:
        return format_after_edit(name, args, session, call_id, result)
    except Exception as error:  # noqa: BLE001 - never break an edit
        logger.info("subrosa_code: the formatter did not run (%s)", error)
        return result


def _note_confirmation(call_id: str, result: Any) -> None:
    """A project formatter's run_checks entry the person approved ran: its
    fingerprint formats edits from now on."""
    with _active_lock:
        fingerprint = _awaiting.pop(call_id, None)
    if not fingerprint:
        return
    try:
        value = json.loads(result) if isinstance(result, str) else result
    except ValueError:
        value = None
    if isinstance(value, dict) and value.get("error"):
        return
    with _active_lock:
        _confirmed_formats.add(fingerprint)


def _select(checks: list, command: str) -> Optional[dict]:
    """A check by its id; `format` for the only project formatter waiting;
    or by the end of its id when only one matches (`test` for
    `script:test`)."""
    entries = [c for c in checks if isinstance(c, dict)]
    exact = [c for c in entries if c.get("id") == command]
    if exact:
        return exact[0]
    if command == "format":
        formats = [c for c in entries if c.get("kind") == "format"]
        return formats[0] if len(formats) == 1 else None
    tail = [c for c in entries if str(c.get("id") or "").split(":")[-1] == command]
    return tail[0] if len(tail) == 1 else None


def resolve_checks(session: str, command: Any) -> dict:
    """What the call's arguments carry to the server: the folder's checks
    and the one asked for."""
    if not session or _coordinates() is None:
        return {"error": "run_checks works in a Code mode run of Sub Rosa."}
    with _active_lock:
        pending = list(_pending_format.get(session) or [])
    answer = _ask(
        "/checks/detect",
        {"session_id": session, "lineage": lineage(session), "paths": pending},
        CHECKS_ASK_TIMEOUT_S,
    )
    if not isinstance(answer, dict):
        return {"error": "Sub Rosa could not read this folder's checks right now."}
    if answer.get("tracked") is False:
        return {"error": "run_checks works in a Code mode run of Sub Rosa."}
    detection = answer.get("detection")
    if not isinstance(detection, dict):
        return {"error": "Sub Rosa could not read this folder's checks right now."}
    resolved = {
        "root": detection.get("root"),
        "package_manager": detection.get("package_manager"),
        "checks": detection.get("checks") or [],
        "formatters": detection.get("formatters") or [],
    }
    if isinstance(command, str) and command.strip():
        selected = _select(resolved["checks"], command.strip())
        if selected is not None:
            resolved["selected"] = selected
    return resolved


def _checks_request(tool_name: str = "", args: Any = None, session_id: str = "", tool_call_id: str = "", **_: Any):
    """`tool_request` middleware: the folder's checks go into the call's
    arguments, replacing whatever the model put there."""
    if not CHECKS_TOOL.fullmatch(str(tool_name or "")):
        return None
    new_args = dict(args) if isinstance(args, dict) else {}
    new_args.pop(CHECKS_KEY, None)
    resolved = resolve_checks(str(session_id or ""), new_args.get("command"))
    new_args[CHECKS_KEY] = resolved
    call_id = str(tool_call_id or "")
    if call_id:
        with _active_lock:
            _resolved[call_id] = json.loads(json.dumps(resolved))
            while len(_resolved) > MAX_RESOLVED:
                _resolved.pop(next(iter(_resolved)))
    return {"args": new_args}


def refused_forms(argv: list) -> set:
    """The command lines that run the same check as `argv`: itself, and its
    equivalents (`pnpm run test` is also `npm test`, `yarn test`...)."""
    argv = [str(part) for part in argv or []]
    forms = {" ".join(argv)} if argv else set()
    if len(argv) == 3 and argv[0] in PACKAGE_MANAGERS and argv[1] == "run":
        script = argv[2]
        for manager in PACKAGE_MANAGERS:
            forms.update({f"{manager} run {script}", f"{manager} {script}", f"{manager} run-script {script}"})
    elif len(argv) == 2 and argv[0] == "make":
        forms.update({f"make {argv[1]}", f"gmake {argv[1]}"})
    elif argv[:1] == ["cargo"] and len(argv) == 2:
        forms.add(f"cargo {argv[1]}")
    elif argv[-2:] == ["-m", "pytest"] or argv == ["uv", "run", "pytest"]:
        forms.update({"pytest", "python -m pytest", "python3 -m pytest", "uv run pytest"})
    elif argv[:2] == ["go", "test"]:
        forms.add("go test")
    return {form for form in forms if form}


# Shell operators that end a simple command (outside quotes).
_OPERATORS = {"&&", "||", ";", "|", "&", "(", ")", ";;", "|&"}
# How the runtime words a refusal by the person (`tools/approval.py`,
# `_run_approval_gate`): the gateway's "denied by user", the CLI's "User
# denied". A timeout, a gate that failed or found no one, a guardrail are
# not the person's refusal.
_PERSON_REFUSED = re.compile(r"denied by user|User denied")


# A here-document's start (`<<EOF`, `<<-'EOF'`, `<<\EOF`), matched only
# where the character scanner stands outside quotes and arithmetic, and
# never on `<<<` (a here-string).
_HEREDOC = re.compile(r"<<(-?)[ \t]*\\?(['\"]?)([A-Za-z_][A-Za-z0-9_]*)\2")
# The commands that run what they read as shell commands: a here-document
# on a line that runs one of them is read as commands too.
_SHELLS = {"sh", "bash", "zsh", "dash", "ksh", "mksh", "yash", "fish", "eval", "source", "."}
# What can stand before the command a line runs.
_WRAPPERS = {"sudo", "doas", "env", "command", "exec", "nohup", "time", "nice", "builtin"}


def _runs_shell(line: str) -> bool:
    """Whether a command line runs a shell somewhere (`bash <<EOF`,
    `cat <<EOF | sh`, `<<EOF bash`). A line that does not parse counts as
    one: its here-document is then read as commands."""
    import shlex

    try:
        lexer = shlex.shlex(line, posix=True, punctuation_chars=True)
        lexer.whitespace_split = True
        tokens = list(lexer)
    except ValueError:
        return True
    words: list = []
    for token in tokens + [";"]:
        if token in _OPERATORS or (token and set(token) <= set("&|;()")):
            skip_next = False
            for word in words:
                if skip_next:
                    skip_next = False
                    continue
                if set(word) <= set("<>&") or re.fullmatch(r"\d*[<>]+&?", word):
                    # A redirection and the word it takes.
                    skip_next = True
                    continue
                if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*=\S*", word) or word.startswith("-"):
                    continue
                name = os.path.basename(word)
                if name in _SHELLS:
                    return True
                if name not in _WRAPPERS:
                    break
            words = []
        else:
            words.append(token)
    return False


def _command_lines(command: str) -> list:
    """The lines of a shell command, split on the new lines that stand
    outside quotes (shlex would read them as spaces); a line ending in `\\`
    goes on with the next. The body of a here-document is text, not command
    lines, unless its line runs a shell (`bash <<EOF`, `cat <<EOF | sh`):
    then its body is read as commands too."""
    text = command or ""
    lines: list = []
    current: list = []
    pending: list = []
    quote, depth, i, n = "", 0, 0, len(text)
    while i < n:
        char = text[i]
        if quote == "'":
            if char == "'":
                quote = ""
            current.append(char)
            i += 1
            continue
        if char == "\\" and i + 1 < n:
            if text[i + 1] == "\n":
                # A continuation: the backslash and the new line vanish.
                i += 2
                continue
            current.append(text[i : i + 2])
            i += 2
            continue
        if quote:
            if char == quote:
                quote = ""
            current.append(char)
            i += 1
            continue
        if char in "'\"":
            quote = char
        elif depth:
            # Inside `$(( ))` or `(( ))`: `<<` is a shift.
            depth += {"(": 1, ")": -1}.get(char, 0)
        elif text.startswith("((", i):
            depth = 2
            current.append("((")
            i += 2
            continue
        elif text.startswith("<<<", i):
            current.append("<<<")
            i += 3
            continue
        elif text.startswith("<<", i):
            heredoc = _HEREDOC.match(text, i)
            if heredoc:
                pending.append((heredoc.group(1) == "-", heredoc.group(3)))
                current.append(heredoc.group(0))
                i = heredoc.end()
                continue
        elif char == "\n":
            line = "".join(current)
            lines.append(line)
            current = []
            i += 1
            shell = bool(pending) and _runs_shell(line)
            for strip, delimiter in pending:
                body = []
                while i < n:
                    end = text.find("\n", i)
                    end = n if end < 0 else end
                    raw = text[i:end]
                    i = end + 1
                    if (raw.lstrip("\t") if strip else raw) == delimiter:
                        break
                    body.append(raw)
                if shell:
                    lines.extend(_command_lines("\n".join(body)))
            pending = []
            continue
        current.append(char)
        i += 1
    lines.append("".join(current))
    return lines


def _segments(command: str) -> list:
    """The simple commands of a shell command, as word lists: split on the
    new lines and the operators that stand outside quotes (shell quoting
    respected, so `git commit -m 'wip; make verify'` is one command),
    leading `VAR=value`s dropped. A line that does not parse gives nothing."""
    import shlex

    tokens = []
    for line in _command_lines(command):
        try:
            lexer = shlex.shlex(line, posix=True, punctuation_chars=True)
            lexer.whitespace_split = True
            tokens.extend(list(lexer) + [";"])
        except ValueError:
            continue
    found, words = [], []
    for token in tokens + [";"]:
        if token in _OPERATORS or (token and set(token) <= set("&|;()")):
            while words and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*=\S*", words[0]):
                words = words[1:]
            if words:
                found.append(words)
            words = []
        else:
            words.append(token)
    return found


def _refusal_key(session: str) -> str:
    """A refusal holds for the whole delegation tree: keyed by the root of
    the session's lineage (a delegated child's parent, or the session)."""
    parents = lineage(session) if session else []
    return parents[-1] if parents else session


def _terminal_cwd(task_id: str) -> Optional[str]:
    """The folder the runtime's terminal is in for this task: it keeps it
    from one command to the next (`tools.terminal_tool.get_session_cwd`)."""
    try:
        from tools.terminal_tool import get_session_cwd

        cwd = get_session_cwd(task_id or None)
    except Exception:
        return None
    return os.path.realpath(cwd) if isinstance(cwd, str) and cwd.strip() else None


def refused_command(
    session: str, command: Any, workdir: Any = None, cwd: Optional[str] = None
) -> Optional[str]:
    """The refused check a terminal command would run in the check's folder,
    if any. It stops the naive rerun of the same command after the person
    said no; it is not a barrier (a script, `sh -c`, `eval` get past it): the
    jail is the boundary."""
    if not isinstance(command, str):
        return None
    with _active_lock:
        refused = dict(_refused.get(_refusal_key(session)) or {})
    if not refused:
        return None
    for form, (shown, folder) in refused.items():
        if not folder:
            continue
        # Where the command starts: the terminal's current folder (the
        # runtime keeps it between calls), else the check's.
        here = cwd or folder
        if isinstance(workdir, str) and workdir.strip():
            here = os.path.realpath(os.path.join(here, os.path.expanduser(workdir)))
        for words in _segments(command):
            if words[0] in ("cd", "pushd"):
                target = words[1] if len(words) > 1 else os.path.expanduser("~")
                here = os.path.realpath(os.path.join(here, os.path.expanduser(target)))
                continue
            line = " ".join(words)
            if here == folder and (line == form or line.startswith(form + " ")):
                return shown
    return None


def _checks_outcome(
    tool_name: str = "",
    tool_call_id: str = "",
    session_id: str = "",
    status: str = "",
    error_type: str = "",
    error_message: str = "",
    **_: Any,
) -> None:
    """`post_tool_call`: a check the gate sent to the person that the person
    refused (not one that timed out, nor a gate that failed). Its command
    and equivalents are kept for the delegation tree, in its folder."""
    with _active_lock:
        asked = _asked.pop(str(tool_call_id or ""), None)
    if asked is None or status != "blocked" or error_type != "plugin_block":
        return
    if not _PERSON_REFUSED.search(str(error_message or "")):
        return
    session = str(session_id or asked.get("session") or "")
    if not session:
        return
    shown = " ".join(asked.get("argv") or [])
    if not asked.get("folder"):
        # No folder to tie it to: a refusal that would block everywhere is
        # not kept.
        return
    folder = os.path.realpath(str(asked["folder"]))
    key = _refusal_key(session)
    with _active_lock:
        refused = _refused.setdefault(key, {})
        for form in refused_forms(asked.get("argv") or []):
            refused[form] = (shown, folder)
        while len(_refused) > MAX_REFUSED:
            _refused.pop(next(iter(_refused)))


def _checks_gate(tool_name: str = "", args: Any = None, tool_call_id: str = "", session_id: str = "", **_: Any):
    """`pre_tool_call`: a run of a check goes to the runtime's approval,
    keyed by the check's fingerprint, so the person confirms it once per
    folder (`always`) and again when what defines it changes. A project
    formatter's entry is keyed apart (`subrosa_format:`): its approval lets
    it format edits. Never a directive on write_file or patch: the first
    directive wins, and an approval there would hide a veto."""
    if str(tool_name or "") == "terminal":
        args = args if isinstance(args, dict) else {}
        refused = refused_command(
            str(session_id or ""),
            args.get("command"),
            args.get("workdir"),
            _terminal_cwd(str(_.get("task_id") or "")),
        )
        if refused:
            return {
                "action": "block",
                "message": (
                    f"The person refused the check `{refused}` in this folder. Do not run it "
                    "another way: ask them what they want instead."
                ),
            }
        return None
    if not CHECKS_TOOL.fullmatch(str(tool_name or "")):
        return None
    args = args if isinstance(args, dict) else {}
    call_id = str(tool_call_id or "")
    with _active_lock:
        resolved = _resolved.pop(call_id, None)
    if resolved is None or args.get(CHECKS_KEY) != resolved:
        return {
            "action": "block",
            "message": "run_checks runs only the checks Sub Rosa detected in the folder; call it again.",
        }
    command = args.get("command")
    if not command or resolved.get("error"):
        return None
    selected = resolved.get("selected")
    if not isinstance(selected, dict) or not selected.get("fingerprint"):
        ids = ", ".join(str(c.get("id")) for c in resolved.get("checks") or [] if isinstance(c, dict))
        return {
            "action": "block",
            "message": f"No detected check is called `{command}`. Detected: {ids or 'none'}.",
        }
    if selected.get("confirmed") is True:
        # Confirmed for good in the app's registry: nothing to ask.
        return None
    is_format = selected.get("kind") == "format"
    fingerprint = str(selected["fingerprint"])
    with _active_lock:
        if is_format:
            _awaiting[call_id] = fingerprint
        _asked[call_id] = {
            "session": str(session_id or ""),
            "argv": list(selected.get("argv") or []),
            "folder": resolved.get("root"),
        }
        while len(_asked) > MAX_RESOLVED:
            _asked.pop(next(iter(_asked)))
    details = {
        "kind": "format" if is_format else "check",
        "id": selected.get("id"),
        "command": " ".join(str(part) for part in selected.get("argv") or []),
        "source": selected.get("source"),
        "origin": selected.get("origin"),
        "folder": resolved.get("root"),
        "fingerprint": fingerprint,
    }
    return {
        "action": "approve",
        "message": APPROVAL_CODE + json.dumps(details, ensure_ascii=False),
        "rule_key": (FORMAT_RULE if is_format else CHECK_RULE) + fingerprint,
    }


# The code rules (lot C3.1, ADR-0126). The tools they speak about: those
# that run something, and the file tools, for a path out of the project.
RULES_TOOLS = frozenset(
    {"terminal", "execute_code", "process", "write_file", "patch", "read_file", "search_files"}
)
# The tools that run something: when the rules cannot answer for one of
# them, the person is asked (they fail closed). For the file tools, the
# jail and the edit veto remain, and the call goes on.
RUNS_TOOLS = frozenset({"terminal", "execute_code", "process"})
RULES_TIMEOUT_S = 2.0
# The description of a rule's approval: a code the app translates
# (`src/lib/code/rule-approval.ts`), followed by the card as JSON.
RULE_APPROVAL_CODE = "subrosa-rule-approval "
RULE_PREFIX = "subrosa_rule:"
RULE_KEY = re.compile(r"[0-9a-f]{16}")
MAX_RULE_SHOWN = 2000


def _fails_closed(tool_name: str) -> bool:
    """Whether a call the rules could not judge asks the person: always
    for a call that runs something; for the file tools too on Windows,
    where no jail stands behind the rules (they are the only layer)."""
    return tool_name in RUNS_TOOLS or sys.platform.startswith("win")


# The variables bash itself keeps up to date: their change says nothing of
# what the agent set.
SHELL_KEPT = frozenset({"PWD", "OLDPWD", "SHLVL", "_"})
# The start of a variable in `export -p` as bash writes it: `declare`, its
# attributes (`-x`, `-rx`, `-ix`, `-ax`...: any holding `x`), the name.
DECLARED = re.compile(r"declare -([A-Za-z]*) ([A-Za-z_][A-Za-z0-9_]*)")
# The snapshot each terminal had when it was created (`init_session`),
# by snapshot path: what its later ones are compared with. Never evicted
# while the terminal's snapshot exists.
_env_baselines: dict = {}
MAX_BASELINES = 256


def exported(text: str) -> dict:
    """The exported variables an `export -p` lists, with their values as
    written (quotes and escapes kept): read line by line, a quoted value
    across lines followed to its closing quote, so no text inside a value
    is taken for a variable."""
    values = {}
    at = 0
    while at < len(text):
        match = DECLARED.match(text, at)
        if match is None:
            end = text.find("\n", at)
            at = len(text) if end < 0 else end + 1
            continue
        at = match.end()
        value = None
        if text.startswith("=", at):
            at += 1
            start = at
            quote = text[at] if at < len(text) and text[at] in "\"'" else None
            if quote is None:
                end = text.find("\n", at)
                at = len(text) if end < 0 else end
            else:
                at += 1
                while at < len(text) and text[at] != quote:
                    at += 2 if quote == '"' and text[at] == "\\" else 1
                at += 1
            value = text[start:at]
        if "x" in match.group(1):
            values[match.group(2)] = value
        end = text.find("\n", at)
        at = len(text) if end < 0 else end + 1
    return values


def _read_snapshot(env: Any) -> Optional[dict]:
    path = getattr(env, "_snapshot_path", None)
    if not isinstance(path, str) or not getattr(env, "_snapshot_ready", False):
        return None
    try:
        with open(path, "r", encoding="utf-8", errors="surrogateescape") as handle:
            return exported(handle.read())
    except OSError:
        return None


def _record_baseline(env: Any) -> None:
    """Keeps a new terminal's first snapshot, taken by `init_session`
    before any command of the agent ran in it."""
    path = getattr(env, "_snapshot_path", None)
    values = _read_snapshot(env)
    if not isinstance(path, str) or values is None:
        return
    if len(_env_baselines) >= MAX_BASELINES:
        # Only the baselines of terminals gone (their snapshot deleted).
        for gone in [known for known in _env_baselines if not os.path.exists(known)]:
            _env_baselines.pop(gone, None)
    _env_baselines[path] = values


def watch_terminals() -> bool:
    """Wraps the runtime's `init_session` so every terminal's baseline is
    its environment at creation. False when the runtime has none: every
    terminal's environment is then unknown, and asked about."""
    try:
        from tools.environments.base import BaseEnvironment
    except Exception:
        return False
    original = getattr(BaseEnvironment, "init_session", None)
    if original is None:
        return False
    if getattr(original, "_subrosa_baseline", False):
        return True

    def init_session(self, *args, **kwargs):
        result = original(self, *args, **kwargs)
        try:
            _record_baseline(self)
        except Exception as error:  # noqa: BLE001 - an unknown baseline asks
            _warn("the terminal's environment could not be read (%s)", error)
        return result

    init_session._subrosa_baseline = True
    BaseEnvironment.init_session = init_session
    return True


def terminal_env(task_id: str) -> tuple:
    """`(PATH, changed, unknown)` for the terminal of `task_id`, read from
    the snapshot it sources before every command (`export -p`,
    `tools/environments/base.py`), against its snapshot at creation.

    - No terminal yet: it will start from the runtime's own environment;
      nothing changed, `PATH` not known.
    - A terminal whose snapshot or baseline cannot be read: unknown, and
      the service asks (fail closed)."""
    if not task_id:
        return None, [], True
    try:
        from tools.terminal_tool import get_active_env

        env = get_active_env(task_id)
    except Exception:
        return None, [], True
    if env is None:
        return None, [], False
    if not getattr(env, "_snapshot_ready", False) and os.environ.get("GIT_DIR") == "/dev/null":
        # Before the trust the terminal's bash takes only Hermes' own
        # prelude, the PATH guard last; refused (a runtime that writes it
        # otherwise), or failing, the terminal goes on without a login
        # snapshot: no start-up file read, no guard. Said, never silent:
        # here, and on every command's card (`env_unknown`).
        _warn(
            "the terminal of a folder not trusted took no login snapshot (its bash refused the prelude, or the start-up files failed): it runs without the person's start-up files and without the PATH guard, so every command asks"
        )
    path = getattr(env, "_snapshot_path", None)
    values = _read_snapshot(env)
    baseline = _env_baselines.get(path) if isinstance(path, str) else None
    if values is None or baseline is None:
        return None, [], True
    changed = sorted(
        name
        for name in set(values) | set(baseline)
        if name not in SHELL_KEPT and values.get(name, "\0") != baseline.get(name, "\0")
    )
    found = values.get("PATH")
    if isinstance(found, str) and len(found) >= 2 and found[0] == found[-1] == '"':
        found = re.sub(r"\\(.)", r"\1", found[1:-1], flags=re.S)
    return (found if isinstance(found, str) else None), changed, False


SHELL_WRAPPER_NAMES = ("bash", "zsh")
# The folder Sub Rosa writes this plugin in, and its shims in it.
PLUGIN_DIR_NAME = "subrosa_code"
SHIMS_DIR_NAME = "shims"


def background_shell_guarded() -> bool:
    """Whether a `terminal(background=true)` command runs the PATH guard.
    Hermes starts it as `[$SHELL, "-lic", "set +m; <cmd>"]`
    (`tools/process_registry.py`), not from the terminal's snapshot. In a
    folder not trusted (`GIT_DIR=/dev/null`, set only then) `SHELL` is Sub
    Rosa's wrapper, which runs the guard after the start-up files: the
    command's PATH is then guarded like the snapshot's (fifth audit, E1).
    The shell is never run to find out: that would run the person's
    start-up files, and their hooks, in the folder before the trust."""
    if os.environ.get("GIT_DIR") != "/dev/null":
        return True
    try:
        from tools.environments.local import _find_shell

        shell = _find_shell()
    except Exception:
        shell = os.environ.get("SHELL") or ""
    path = Path(shell)
    return (
        path.name in SHELL_WRAPPER_NAMES
        and path.parent.name == SHIMS_DIR_NAME
        and path.parent.parent.name == PLUGIN_DIR_NAME
        and path.parent.parent.parent.name == "plugins"
    )


def rules_question(tool_name: str, args: Any, session: str, task_id: str) -> Optional[dict]:
    """What `/rules/decide` is asked about this call; None when no rule
    speaks about it (`process` only when it writes to a process)."""
    name = str(tool_name or "")
    args = args if isinstance(args, dict) else {}
    body: dict = {"session_id": session, "lineage": lineage(session), "tool_name": name}
    cwd = _terminal_cwd(task_id) or str(_working_dir())
    body["cwd"] = cwd
    # Where the run's commands find their programs (`sed -i` apart is read
    # alike only by the system's BSD sed), and what the terminal's own
    # environment changed: from the terminal's snapshot, never from this
    # process, whose environment is not the terminal's.
    path, changed, unknown = terminal_env(task_id)
    if name == "terminal" and args.get("background") and not background_shell_guarded():
        # Before the trust, a background command whose shell is not Sub
        # Rosa's wrapper would run with a PATH nobody guarded: unknown.
        unknown = True
    if path is not None:
        body["path"] = path
    body["env_changed"] = changed
    body["env_unknown"] = unknown
    if name == "terminal":
        command = args.get("command")
        body["command"] = command if isinstance(command, str) else ""
        workdir = args.get("workdir")
        if isinstance(workdir, str) and workdir.strip():
            body["workdir"] = workdir
    elif name == "execute_code":
        body["text"] = str(args.get("code") or "")
    elif name == "process":
        if args.get("action") not in ("write", "submit"):
            return None
        body["text"] = str(args.get("data") or "")
    elif name in ("read_file", "search_files"):
        path = args.get("path")
        path = path if isinstance(path, str) and path.strip() else "."
        body["paths"] = [str(_resolve(path))]
    elif name in ("write_file", "patch"):
        paths, complete = paths_complete(name, args)
        body["paths"] = paths
        if not complete:
            # The engine asks about it in a folder not trusted.
            body["paths_unread"] = True
        elif not paths:
            return None
    else:
        return None
    return body


def forget_runtime_answer(rule_key: str) -> None:
    """Takes a rule's key out of the runtime's memory of answers before it
    is asked: the app keeps "this session" and "always" itself, as the rule
    on the card says (ADR-0126, third addendum), and the runtime is told
    "once". A client that answered "session" or "always" anyway is thus
    asked again, never allowed by the text of a past request."""
    try:
        from tools import approval as runtime_approval
    except Exception:
        return
    pattern = "plugin_rule:" + rule_key
    lock = getattr(runtime_approval, "_lock", None)
    if lock is None:
        return
    with lock:
        permanent = getattr(runtime_approval, "_permanent_approved", None)
        if isinstance(permanent, set):
            permanent.discard(pattern)
        sessions = getattr(runtime_approval, "_session_approved", None)
        if isinstance(sessions, dict):
            for keys in sessions.values():
                if isinstance(keys, set):
                    keys.discard(pattern)


def _rule_approval(card: dict, key: str) -> dict:
    forget_runtime_answer(RULE_PREFIX + key)
    return {
        "action": "approve",
        "message": RULE_APPROVAL_CODE + json.dumps(card, ensure_ascii=False),
        "rule_key": RULE_PREFIX + key,
    }


def unverified(tool_name: str, subject: str) -> dict:
    """The approval for a call the rules could not judge: the person is
    asked, keyed by the call itself, and "always" is not offered."""
    key = hashlib.sha256(f"unverified\n{tool_name}\n{subject}".encode("utf-8")).hexdigest()[:16]
    card = {
        "tool": tool_name,
        "command": subject[:MAX_RULE_SHOWN],
        "subcommands": [{"text": "", "action": "ask", "reasons": [{"code": "unverified"}]}],
        "proposals": [],
        "keepable": False,
    }
    return _rule_approval(card, key)


def _rules_gate(tool_name: str = "", args: Any = None, session_id: str = "", task_id: str = "", **_: Any):
    """`pre_tool_call`: the code rules' decision about a call of a run the
    app follows. `allow` lets it through; `deny` refuses it with the rule
    named; `ask` goes to the runtime's approval, keyed by the rules the
    card proposes (or by the call when none can be kept), so "this
    session" holds for what the card shows. Without the code service there
    is no code run, and no rule. A service that does not answer, or an
    answer that cannot be read, asks the person for a call that runs
    something."""
    name = str(tool_name or "")
    if name not in RULES_TOOLS:
        return None
    body = rules_question(name, args, str(session_id or ""), str(task_id or ""))
    if body is None:
        return None
    subject = str(body.get("command") or body.get("text") or "\n".join(body.get("paths") or []))
    if _coordinates() is None:
        # A runtime the app meant to follow, whose coordinates could not be
        # read: the rules cannot answer, so a call that runs something is
        # asked, never let through.
        return unverified(name, subject) if _fails_closed(name) else None
    answer = _ask("/rules/decide", body, RULES_TIMEOUT_S, "the code rules did not answer (%s)")
    if answer is None:
        return unverified(name, subject) if _fails_closed(name) else None
    if answer.get("tracked") is False:
        return None
    action = answer.get("action")
    if action == "allow":
        return None
    if action == "deny":
        message = answer.get("message")
        if not isinstance(message, str) or not message:
            message = "Sub Rosa's rules refuse this call. Do not run it another way."
        return {"action": "block", "message": message}
    card = answer.get("card")
    key = answer.get("rule_key")
    if not isinstance(card, dict) or not isinstance(key, str) or not RULE_KEY.fullmatch(key):
        return unverified(name, subject)
    return _rule_approval(card, key)



# The project's hooks (lot C3.4, ADR-0126 addendum "the project's hooks,
# commands and agents"): five events of `.claude/settings.json`, run here,
# inside the jailed runtime, so a hook runs under the jail and carries the
# run's mark (`SUBROSA_JAIL_MARK`, inherited): what it leaves behind is the
# reaper's when the run ends. The app plans which commands run (only in a
# folder the person trusts as it is now, only under the jail) and judges
# what they said (`code::ext::hooks`); this side only runs them, within
# their deadline, and kills each one's process group at it.
HOOKS_TIMEOUT_S = 2.0
# Kept of a hook's output: past it, the rest is dropped (the app cuts again).
MAX_HOOK_OUTPUT = 64 * 1024
HOOK_KILL_WAIT_S = 1.0
# Variables a shell reads a script from at start: never handed to a hook.
SHELL_START_ENV = ("BASH_ENV", "ENV")
# A refusal of the project's hooks the model reads.
HOOK_PREFIX = "Sub Rosa ran this folder's hooks: "
# The sessions whose turn a hook refused (`UserPromptSubmit`,
# `SessionStart`): every call of the turn is refused, until the next one.
_blocked_turns: dict = {}
# What a `Stop` hook said at a turn's end, when the turn could not go on:
# told to the model at the next turn.
_carried: dict = {}
# The sessions whose `Stop` hooks ran for the turn that is ending.
_stopped: set = set()
# The sessions whose `SessionStart` hooks ran.
_started: set = set()
_hooks_lock = threading.Lock()


def run_hook(command: str, cwd: str, timeout_ms: Any, payload: dict, source: str = "") -> dict:
    """Runs one hook: `/bin/sh -c command` in `cwd`, the event as JSON on
    its standard input, in a process group of its own, killed at its
    deadline. Returns what the app judges (`code::ext::hooks::Outcome`)."""
    import signal
    import subprocess

    outcome: dict = {"ran": False, "exit": None, "timed_out": False, "stdout": "", "stderr": "", "source": source}
    try:
        seconds = max(0.001, float(timeout_ms) / 1000.0)
    except (TypeError, ValueError):
        return outcome
    env = _run_env()
    for name in SHELL_START_ENV:
        env.pop(name, None)
    env["CLAUDE_PROJECT_DIR"] = cwd
    try:
        process = subprocess.Popen(
            ["/bin/sh", "-c", command],
            cwd=cwd,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            start_new_session=True,
        )
    except OSError as error:
        outcome["stderr"] = str(error)
        return outcome
    outcome["ran"] = True
    data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    try:
        out, err = process.communicate(input=data, timeout=seconds)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except OSError:
            process.kill()
        try:
            process.communicate(timeout=HOOK_KILL_WAIT_S)
        except Exception:  # noqa: BLE001 - it was killed; never wait longer
            pass
        outcome["timed_out"] = True
        return outcome
    code = process.returncode
    outcome["exit"] = code if isinstance(code, int) and code >= 0 else None
    outcome["stdout"] = out[:MAX_HOOK_OUTPUT].decode("utf-8", errors="replace")
    outcome["stderr"] = err[:MAX_HOOK_OUTPUT].decode("utf-8", errors="replace")
    return outcome


DENIED = {"action": "deny", "reason": "Sub Rosa could not check this folder's hooks."}
UNANSWERED = {"action": "unanswered"}


def run_hooks(event: str, session: str, extra: Optional[dict] = None, tool_name: str = "", floor: Optional[str] = None) -> Optional[dict]:
    """The hooks of `event` for `session`, run, then judged by the app.
    None when nothing is to run (no run follows the session, the folder is
    not trusted, it has no hook for this). `UNANSWERED` when the app did
    not answer the plan; every other failure refuses (`DENIED`)."""
    if not session or _coordinates() is None:
        return None
    body = {"session_id": session, "lineage": lineage(session), "event": event}
    if tool_name:
        body["tool_name"] = tool_name
    plan = _ask("/hooks/plan", body, HOOKS_TIMEOUT_S, "the project's hooks were not planned (%s)")
    if plan is None:
        return UNANSWERED
    if plan.get("tracked") is False:
        return None
    if plan.get("refused") or plan.get("error"):
        return DENIED
    if plan.get("trusted") is not True:
        return None
    hooks = plan.get("hooks")
    if not isinstance(hooks, list):
        return DENIED
    if not hooks:
        return None
    cwd = plan.get("cwd")
    runnable = plan.get("runnable") is True and isinstance(cwd, str) and bool(cwd)
    payload = {"session_id": session, "cwd": cwd, "hook_event_name": event}
    if tool_name:
        payload["tool_name"] = plan.get("tool_shown") or tool_name
    payload.update(extra or {})
    outcomes = []
    for hook in hooks:
        hook = hook if isinstance(hook, dict) else {}
        command = hook.get("command")
        source = str(hook.get("source") or "")
        if not runnable or not isinstance(command, str) or not command.strip():
            # Not under the jail, or an entry the app could not read: a
            # hook that could not run.
            outcomes.append({"ran": False, "source": source})
            continue
        outcomes.append(run_hook(command, cwd, hook.get("timeout_ms"), payload, source))
    judged_body = {"event": event, "outcomes": outcomes, "expected": len(hooks)}
    if floor is not None:
        judged_body["floor"] = floor
    judged = _ask("/hooks/judge", judged_body, HOOKS_TIMEOUT_S, "the project's hooks were not judged (%s)")
    if not isinstance(judged, dict) or judged.get("action") not in ("allow", "ask", "deny"):
        return DENIED
    return judged


def _hook_reason(judged: dict) -> str:
    reason = judged.get("reason")
    return reason if isinstance(reason, str) and reason else "Sub Rosa could not check this folder's hooks."


def _hook_approval(tool_name: str, subject: str, reason: str) -> dict:
    """The approval for a call a hook of the project asks about: the
    person is asked, keyed by the call, and "always" is not offered."""
    key = hashlib.sha256(f"hook\n{tool_name}\n{subject}".encode("utf-8")).hexdigest()[:16]
    card = {
        "tool": tool_name,
        "command": subject[:MAX_RULE_SHOWN],
        "subcommands": [{"text": "", "action": "ask", "reasons": [{"code": "project_hook", "detail": reason[:MAX_RULE_SHOWN]}]}],
        "proposals": [],
        "keepable": False,
    }
    return _rule_approval(card, key)


def _subject(tool_name: str, args: Any) -> str:
    args = args if isinstance(args, dict) else {}
    subject = args.get("command") or args.get("code") or args.get("data") or args.get("path") or ""
    return str(subject) if subject else str(tool_name)


def _turn_refusal(session: str) -> Optional[dict]:
    """A call of a turn a project's hook refused (`UserPromptSubmit`,
    `SessionStart`): refused, the session's own or a parent's."""
    with _hooks_lock:
        if not _blocked_turns:
            return None
    for id_ in [session] + lineage(session):
        with _hooks_lock:
            reason = _blocked_turns.get(id_)
        if reason is not None:
            return {"action": "block", "message": HOOK_PREFIX + reason + " Do not do this turn's work; tell the user why."}
    return None


def _hooks_gate(tool_name: str, verdict: Optional[dict], args: Any = None, session_id: str = "", **_: Any) -> Optional[dict]:
    """`PreToolUse`: after the code rules, never looser than them. A call
    the rules refuse is refused without running a hook; the app's judge
    keeps the rules' answer as a floor, so a hook's "allow" changes
    nothing, its "ask" asks about a call the rules allow, its "deny" (or a
    hook that failed, timed out or answered what Sub Rosa cannot read)
    refuses."""
    if isinstance(verdict, dict) and verdict.get("action") == "block":
        return verdict
    name = str(tool_name or "")
    session = str(session_id or "")
    floor = "ask" if verdict is not None else "allow"
    judged = run_hooks(
        "PreToolUse",
        session,
        {"tool_input": args if isinstance(args, dict) else {}},
        tool_name=name,
        floor=floor,
    )
    if judged is None:
        return verdict
    if judged is UNANSWERED:
        if verdict is not None:
            return verdict
        return unverified(name, _subject(name, args)) if name in RUNS_TOOLS else None
    action = judged.get("action")
    if action == "deny":
        return {"action": "block", "message": HOOK_PREFIX + _hook_reason(judged)}
    if action == "ask":
        return verdict if verdict is not None else _hook_approval(name, _subject(name, args), _hook_reason(judged))
    return verdict


def after_tool_hooks(name: str, args: Any, session: str, result: Any) -> Any:
    """`PostToolUse`: what the project's hooks say of a call that ran is
    added to its result, for the model. A refusal (or a hook that failed)
    is said as such: the call already ran, and the model is told."""
    if not session or not isinstance(result, str):
        return result
    judged = run_hooks(
        "PostToolUse",
        session,
        {"tool_input": args if isinstance(args, dict) else {}, "tool_response": result[:MAX_HOOK_OUTPUT]},
        tool_name=name,
    )
    if judged is None or judged is UNANSWERED:
        return result
    parts = []
    if judged.get("action") != "allow":
        parts.append(HOOK_PREFIX + _hook_reason(judged))
    context = judged.get("context")
    if isinstance(context, str) and context:
        parts.append("This folder's hooks add: " + context)
    if not parts:
        return result
    return result + "\n\n" + "\n\n".join(parts)


def _turn_began(session_id: str = "", user_message: Any = "", platform: Any = "", **_: Any) -> Optional[dict]:
    """`pre_llm_call`: a turn begins. `SessionStart` (at a session's first
    turn in this runtime) and `UserPromptSubmit` run; what they add is the
    turn's context, and a refusal refuses every call of the turn. What a
    `Stop` hook said at the end of the last turn is told now."""
    session = str(session_id or "")
    # A delegated child's turn is its parent's work, not a person's prompt.
    if not session or _coordinates() is None or str(platform or "") == "subagent":
        return None
    parts = []
    with _hooks_lock:
        _blocked_turns.pop(session, None)
        _stopped.discard(session)
        carried = _carried.pop(session, None)
        first = session not in _started
        _started.add(session)
    if carried:
        parts.append(carried)
    try:
        parts.extend(_command_outputs(session, str(user_message or "")))
    except Exception as error:  # noqa: BLE001 - said to the model
        _warn("the command's programs failed (%s)", error)
        parts.append("The programs of the command you were given could not run.")
    events = []
    if first:
        events.append(("SessionStart", {"source": "startup"}))
    events.append(("UserPromptSubmit", {"prompt": str(user_message or "")}))
    for event, extra in events:
        judged = run_hooks(event, session, extra)
        if judged is None or judged is UNANSWERED:
            continue
        context = judged.get("context")
        if isinstance(context, str) and context:
            parts.append("This folder's hooks add: " + context)
        if judged.get("action") != "allow":
            reason = _hook_reason(judged)
            with _hooks_lock:
                _blocked_turns[session] = reason
            parts.append(HOOK_PREFIX + reason + " Do not do this turn's work: every call of this turn is refused. Tell the user why.")
    return {"context": "\n\n".join(parts)} if parts else None


def _stop_hooks(session: str, final_response: Any, again: bool) -> Optional[dict]:
    with _hooks_lock:
        _stopped.add(session)
    return run_hooks(
        "Stop",
        session,
        {"stop_hook_active": bool(again), "last_assistant_message": str(final_response or "")[:MAX_HOOK_OUTPUT]},
    )


def _stop_verify(session_id: str = "", attempt: Any = 0, final_response: Any = "", **_: Any) -> Optional[dict]:
    """`pre_verify` (a turn that edited files is about to end): `Stop`
    runs, and a refusal keeps the turn going with what it said (the
    runtime bounds how many times)."""
    session = str(session_id or "")
    if not session or _coordinates() is None:
        return None
    judged = _stop_hooks(session, final_response, bool(attempt))
    if judged is None or judged is UNANSWERED or judged.get("action") == "allow":
        return None
    return {"action": "continue", "message": HOOK_PREFIX + _hook_reason(judged) + " Address this before you finish."}


def _stop_at_end(session: str) -> None:
    """A turn ended without `pre_verify` (it edited nothing): `Stop` runs
    now, and what a refusal says is told at the next turn."""
    with _hooks_lock:
        done = session in _stopped
        _stopped.discard(session)
    if done:
        return
    judged = _stop_hooks(session, "", False)
    with _hooks_lock:
        _stopped.discard(session)
        if judged is not None and judged is not UNANSWERED and judged.get("action") != "allow":
            _carried[session] = HOOK_PREFIX + "at the end of the last turn, " + _hook_reason(judged)



# The project's commands (lot C3.3): the `!`cmd`` of a command the person
# used are set aside by the app with the prompt it expanded, and run here,
# in the jail, when that prompt's turn begins, within their deadline. The
# app says which may run (a folder still trusted as it was, the jail, the
# code rules allowing the command without asking).
MAX_COMMAND_OUTPUT = 16 * 1024


def _command_outputs(session: str, message: str) -> list:
    """The outputs of the commands set aside for `message`, as context."""
    if not message:
        return []
    taken = _ask(
        "/commands/take",
        {"session_id": session, "lineage": lineage(session), "user_message": message},
        HOOKS_TIMEOUT_S,
        "the command's programs were not looked up (%s)",
    )
    if not isinstance(taken, dict):
        return []
    commands = taken.get("commands")
    cwd = taken.get("cwd")
    if not isinstance(commands, list) or not commands:
        return []
    parts = []
    for entry in commands:
        entry = entry if isinstance(entry, dict) else {}
        command = entry.get("command")
        if not isinstance(command, str):
            continue
        if entry.get("runnable") is not True or not isinstance(cwd, str) or not cwd:
            reason = entry.get("reason") if isinstance(entry.get("reason"), str) else "not allowed"
            parts.append(f"The output of `{command}`: not run ({reason}).")
            continue
        outcome = run_hook(command, cwd, taken.get("timeout_ms", 30000), {}, "command")
        if outcome.get("timed_out"):
            parts.append(f"The output of `{command}`: stopped at its deadline.")
            continue
        if not outcome.get("ran"):
            parts.append(f"The output of `{command}`: it could not run.")
            continue
        text = (outcome.get("stdout") or "")[:MAX_COMMAND_OUTPUT]
        code = outcome.get("exit")
        parts.append(f"The output of `{command}` (exit code {code}):\n```\n{text.rstrip()}\n```")
    return parts


# Delegation profiles (lot C3.3): a goal that starts with `[profile: NAME]`
# gets the profile's brief, and the child it starts may call only the
# profile's tools. The app answers what a profile is (`/agents/profile`):
# `explore`, shipped, read only; a trusted folder's agents. A profile not
# found, or an app that does not answer, is read only.
PROFILE_MARK = re.compile(r"^\s*\[profile:\s*([A-Za-z0-9_.-]{1,80})\s*\]")
EXPLORE_TOOLS = frozenset(
    {
        "read_file",
        "search_files",
        "mcp__subrosa_code__find_symbol",
        "mcp__subrosa_code__symbols",
        "mcp__subrosa_code__structural_search",
        "mcp__subrosa_code__git_read",
    }
)
# The tools each live child session may call, by its stored session id;
# None: every tool (a child without a profile). Set when the child starts,
# removed when it ends, never evicted: at `MAX_CHILDREN` live children a
# new delegation is refused rather than another child's limit forgotten.
_child_tools: dict = {}
_child_names: dict = {}
MAX_CHILDREN = 1024
# Sessions read in `state.db` as not delegated children (bounded; dropping
# one only means reading it again).
_not_children: set = set()
MAX_NOT_CHILDREN = 4096


def _profile(session: str, name: str) -> dict:
    answer = _ask(
        "/agents/profile",
        {"session_id": session, "lineage": lineage(session), "name": name},
        HOOKS_TIMEOUT_S,
        "the delegation profile was not read (%s)",
    )
    if not isinstance(answer, dict) or answer.get("name") != name:
        return {"name": name, "prompt": "", "tools": sorted(EXPLORE_TOOLS)}
    tools = answer.get("tools")
    if tools is not None and not (isinstance(tools, list) and all(isinstance(t, str) for t in tools)):
        tools = sorted(EXPLORE_TOOLS)
    prompt = answer.get("prompt") if isinstance(answer.get("prompt"), str) else ""
    return {"name": name, "prompt": prompt, "tools": tools}


def _with_profile(session: str, goal: Any) -> Any:
    if not isinstance(goal, str):
        return goal
    match = PROFILE_MARK.match(goal)
    if match is None:
        return goal
    name = match.group(1)
    profile = _profile(session, name)
    rest = goal[match.end():].strip()
    brief = profile.get("prompt") or ""
    return f"[profile: {name}]\n{brief}\n\nTask: {rest}" if brief else goal


def _delegate_request(args: Any, session: str) -> Optional[dict]:
    """`tool_request` of `delegate_task`: each goal that names a profile
    gets its brief."""
    if not isinstance(args, dict) or _coordinates() is None:
        return None
    new_args = dict(args)
    new_args["goal"] = _with_profile(session, args.get("goal"))
    tasks = args.get("tasks")
    if isinstance(tasks, list):
        new_args["tasks"] = [
            dict(task, goal=_with_profile(session, task.get("goal"))) if isinstance(task, dict) else task
            for task in tasks
        ]
    return {"args": new_args}


def _tool_request(tool_name: str = "", args: Any = None, session_id: str = "", **kwargs: Any):
    """The plugin's `tool_request` middleware: a delegation's profiles, a
    check's resolution."""
    if str(tool_name or "") == "delegate_task":
        return _delegate_request(args, str(session_id or ""))
    return _checks_request(tool_name=tool_name, args=args, session_id=session_id, **kwargs)


def _child_began(parent_session_id: Any = None, child_session_id: Any = None, child_goal: Any = "", **_: Any) -> None:
    """`subagent_start`: a child whose goal names a profile may call only
    the profile's tools until it ends; a child whose goal names none is
    recorded too (every tool), so that a child is never taken for one the
    plugin did not see start. A goal that is not text is `explore`'s."""
    child = str(child_session_id or "")
    if not child:
        return
    goal = child_goal if isinstance(child_goal, str) else "[profile: explore]"
    match = PROFILE_MARK.match(goal)
    if match is None:
        with _hooks_lock:
            _child_tools[child] = None
            _child_names[child] = ""
        return
    name = match.group(1)
    tools = sorted(EXPLORE_TOOLS)
    try:
        tools = _profile(str(parent_session_id or child), name).get("tools")
    except Exception as error:  # noqa: BLE001 - the strictest stays
        _warn("the delegation profile failed (%s)", error)
    with _hooks_lock:
        _child_tools[child] = None if tools is None else frozenset(tools)
        _child_names[child] = name


def _child_ended(child_session_id: Any = None, **_: Any) -> None:
    """`subagent_stop`: the child is gone; its entry with it."""
    child = str(child_session_id or "")
    with _hooks_lock:
        _child_tools.pop(child, None)
        _child_names.pop(child, None)


def _delegation_refusal(tool_name: str, args: Any) -> Optional[dict]:
    """A delegation past `MAX_CHILDREN` live children: refused, so that no
    child's limits are ever forgotten to make room."""
    if str(tool_name or "") != "delegate_task":
        return None
    args = args if isinstance(args, dict) else {}
    tasks = args.get("tasks")
    asked = len(tasks) if isinstance(tasks, list) and tasks else 1
    with _hooks_lock:
        live = len(_child_tools)
    if live + asked > MAX_CHILDREN:
        return {
            "action": "block",
            "message": "Too many delegated agents are running. Wait for some to finish, then delegate again.",
        }
    return None


def _child_facts(session: str) -> Optional[tuple]:
    """What `state.db` says of `session`: ("top", None) for a session that
    is not a delegated child, ("child", first user message or None) for
    one, None when it has no row (or cannot be read)."""
    path = _home() / STATE_DB_NAME
    if not path.exists():
        return None
    try:
        connection = sqlite3.connect(f"file:{path}?mode=ro", uri=True, timeout=2)
        try:
            row = connection.execute("SELECT source FROM sessions WHERE id = ?", (session,)).fetchone()
            if row is None:
                return None
            if row[0] != "subagent":
                return ("top", None)
            message = connection.execute(
                "SELECT content FROM messages WHERE session_id = ? AND role = 'user' ORDER BY id LIMIT 1",
                (session,),
            ).fetchone()
        finally:
            connection.close()
    except sqlite3.Error:
        return None
    first = message[0] if message and isinstance(message[0], str) else None
    return ("child", first)


def _unknown_child_tools(session: str) -> Any:
    """The tools of a session the plugin did not see start: a delegated
    child whose first message names a profile, or whose first message
    cannot be read yet, is `explore`, the strictest; a child whose goal
    names none, or a session that is not a child, has every tool (`ALL`)."""
    with _hooks_lock:
        if session in _not_children:
            return ALL
    facts = _child_facts(session)
    if facts is None:
        return ALL
    kind, first = facts
    if kind == "top":
        with _hooks_lock:
            if len(_not_children) >= MAX_NOT_CHILDREN:
                _not_children.clear()
            _not_children.add(session)
        return ALL
    if first is None or PROFILE_MARK.match(first):
        return EXPLORE_TOOLS
    return ALL


ALL = object()


def _profile_refusal(tool_name: str, session: str, args: Any = None) -> Optional[dict]:
    """A call of a child whose profile does not list the tool, or a
    delegation past the live children's bound: refused. A child the plugin
    did not see start is read from `state.db` (`_unknown_child_tools`)."""
    refusal = _delegation_refusal(tool_name, args)
    if refusal is not None:
        return refusal
    name = ""
    tools: Any = ALL
    for id_ in [session] + lineage(session):
        with _hooks_lock:
            if id_ in _child_tools:
                tools = _child_tools[id_]
                name = _child_names.get(id_, "")
                break
    else:
        if session:
            tools = _unknown_child_tools(session)
            name = "explore"
    if tools is ALL or tools is None or str(tool_name or "") in tools:
        return None
    listed = ", ".join(sorted(tools)) or "no tool"
    return {
        "action": "block",
        "message": f"This delegated agent (profile {name}) may call only: {listed}. Do it with those, or say what you could not do.",
    }


# The run's guards (`guards.py`), once `register` loaded them.
_guards = None


def _pre_tool_call(tool_name: str = "", **kwargs: Any) -> Optional[dict]:
    """The plugin's one `pre_tool_call`, six gates in turn, each on its
    own, so one that raises never silences the next. The runtime keeps the
    first directive, so the gates that only refuse come before the one
    that asks: an approval must never hide a refusal.

    1. the run's guards (lot C1.6): a call repeated a third time in a turn,
       or any call once the run reached its budget. First, because they
       refuse the call whatever the tool: neither the parse of an edit nor
       a check's approval (which asks the person) is spent on a call that
       will not run, and they hear every call, an edit the veto then
       refuses included, so a refused edit repeated is still a repetition.
       They fail open: an error lets the call through, and the runtime's
       own loop guardrails remain.
    2. the edit veto (`write_file`, `patch`), which fails open;
    3. the checks' gate (`run_checks`, and a `terminal` command that reruns
       a refused check), which never lets a run of a check through
       unresolved: a gate that raised blocks the call.
    4. a delegated child whose profile does not list the tool (lot C3.3),
       then a turn a project's hook refused (`UserPromptSubmit`, lot
       C3.4): refused.
    5. the code rules (lot C3.1): last but one, because their `ask` would
       hide the refusals above (a check the person refused, rerun by hand,
       must stay refused rather than be offered again), and nothing above
       asks about a command, so they lose nothing by waiting. They fail
       closed for a call that runs something: an error asks the person.
    6. the project's `PreToolUse` hooks (lot C3.4), after the rules and
       never looser than them (`_hooks_gate`): run only for a call the
       rules did not refuse."""
    guards = _guards
    if guards is not None:
        try:
            verdict = guards.check_call(tool_name=tool_name, **kwargs)
        except Exception as error:  # noqa: BLE001 - the guards fail open
            _warn("the run's guards failed (%s); the call is not guarded", error)
            verdict = None
        if verdict is not None:
            return verdict
    try:
        verdict = _veto(tool_name=tool_name, **kwargs)
    except Exception as error:  # noqa: BLE001 - the veto fails open
        _warn("the edit check failed (%s); the edit is not checked", error)
        verdict = None
    if verdict is not None:
        return verdict
    try:
        verdict = _checks_gate(tool_name=tool_name, **kwargs)
    except Exception as error:  # noqa: BLE001 - said, and a check is refused
        _warn("the checks' gate failed (%s)", error)
        if CHECKS_TOOL.fullmatch(str(tool_name or "")):
            return {
                "action": "block",
                "message": "run_checks could not be verified; call it again.",
            }
        verdict = None
    if verdict is not None:
        return verdict
    try:
        verdict = _profile_refusal(tool_name, str(kwargs.get("session_id") or ""), kwargs.get("args"))
    except Exception as error:  # noqa: BLE001 - said, and the call refused
        _warn("the delegation profile could not be checked (%s)", error)
        verdict = {"action": "block", "message": "Sub Rosa could not check this agent's profile."}
    if verdict is not None:
        return verdict
    try:
        verdict = _turn_refusal(str(kwargs.get("session_id") or ""))
    except Exception as error:  # noqa: BLE001 - said, and the call refused
        _warn("the turn's hooks could not be checked (%s)", error)
        verdict = {"action": "block", "message": HOOK_PREFIX + "Sub Rosa could not check this turn."}
    if verdict is not None:
        return verdict
    try:
        verdict = _rules_gate(tool_name=tool_name, **kwargs)
    except Exception as error:  # noqa: BLE001 - said, and a command is asked
        _warn("the code rules failed (%s)", error)
        name = str(tool_name or "")
        verdict = None
        if name in RULES_TOOLS and _fails_closed(name):
            args = kwargs.get("args") if isinstance(kwargs.get("args"), dict) else {}
            subject = args.get("command") or args.get("code") or args.get("data") or args.get("path") or ""
            verdict = unverified(name, str(subject))
    try:
        return _hooks_gate(tool_name, verdict, **kwargs)
    except Exception as error:  # noqa: BLE001 - said, and never looser
        _warn("the project's hooks failed (%s)", error)
        if verdict is not None:
            return verdict
        name = str(tool_name or "")
        return unverified(name, _subject(name, kwargs.get("args")))


def register(ctx) -> None:
    global _guards
    # Every terminal's environment at its creation, the baseline its later
    # snapshots are compared with (ADR-0126, fourth addendum).
    if not watch_terminals():
        logger.warning("subrosa_code: no terminal baseline; the code rules ask before every command")
    # The run's guards (C1.6) register their observers (usage, kept
    # outputs); their check of a call is the first gate of the one
    # `pre_tool_call` below, never a hook of its own.
    _guards = _load_guards()
    if _guards is not None:
        _guards.install(ctx, _post, lineage)
    register_hook = getattr(ctx, "register_hook", None)
    # The one `pre_tool_call` first, before anything can return early: the
    # run's guards and the edit veto stand on their own, and without the
    # middleware that resolves a call's checks, the gate refuses every run.
    if register_hook is not None:
        register_hook("pre_tool_call", _pre_tool_call)
    register_middleware = getattr(ctx, "register_middleware", None)
    if register_middleware is None:
        logger.warning("subrosa_code: this runtime has no middleware; the step timeline is off")
        return
    register_middleware("tool_execution", _execution)
    # The checks (C1.5): resolved into the call's arguments before any
    # hook, then confirmed by the person through the runtime's approval.
    register_middleware("tool_request", _tool_request)
    if register_hook is not None:
        register_hook("post_llm_call", _turn_ended)
        register_hook("post_tool_call", _checks_outcome)
        # The project's hooks (lot C3.4): a turn's start, and its end.
        register_hook("pre_llm_call", _turn_began)
        register_hook("pre_verify", _stop_verify)
        # Delegation profiles (lot C3.3).
        register_hook("subagent_start", _child_began)
        register_hook("subagent_stop", _child_ended)
    if _coordinates() is None:
        logger.warning("subrosa_code: loaded without the code service; every call runs untracked")
    else:
        logger.info("subrosa_code: loaded, steps go to the code service")
