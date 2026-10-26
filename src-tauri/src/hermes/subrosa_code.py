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
# How often a failing service is said again in the log.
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
    # applies a rewrite only inside that call's step.
    "subrosa_code": ("find_symbol", "structural_rewrite", "structural_search", "symbols"),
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
V4A_FILE = re.compile(r"^\*\*\* (?:Update|Add|Delete|Move) File: (.+?)(?: -> (.+))?\s*$", re.M)

_active: set = set()
_active_lock = threading.Lock()
_lineage_cache: dict = {}
_last_warning = 0.0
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
    global _last_warning
    now = time.monotonic()
    if now - _last_warning >= WARN_EVERY_S:
        _last_warning = now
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
MAX_REFUSED = 256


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


def _ask(path: str, body: dict, timeout: float) -> Optional[dict]:
    """A request to the code service that is not about the timeline."""
    coordinates = _coordinates()
    if coordinates is None:
        return None
    url, token = coordinates
    request = urllib.request.Request(
        url + path,
        data=json.dumps(body, ensure_ascii=False).encode("utf-8"),
        method="POST",
        headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"},
    )
    try:
        with _opener.open(request, timeout=timeout) as response:
            return json.loads(response.read().decode("utf-8") or "{}")
    except Exception as error:  # noqa: BLE001 - fail open, whatever it was
        _warn("the edit check is unavailable (%s); the edit is not checked", error)
    return None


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
    answer = _ask("/structure/parse", {"files": files}, VETO_TIMEOUT_S)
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
                if len(_refused_new) >= MAX_REFUSED:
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
        return next_call(args)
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
        result = None
        try:
            refusal = apply_refusal(name, began)
            if refusal is not None:
                # Said here, with its real cause: the service would only
                # find no open step for this rewrite.
                result = json.dumps({"error": refusal})
                return result
            result = next_call(args)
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


def _turn_ended(session_id: str = "", **_: Any) -> None:
    """A turn's tool loop is over: none of its calls still runs."""
    session = str(session_id or "")
    if not session or _coordinates() is None:
        return
    _post("/turn/end", {"session_id": session, "lineage": lineage(session)}, TURN_TIMEOUT_S)


def register(ctx) -> None:
    # The edit veto stands on its own: a runtime without middleware still
    # gets it.
    hook = getattr(ctx, "register_hook", None)
    if hook is not None:
        hook("pre_tool_call", _veto)
    register_middleware = getattr(ctx, "register_middleware", None)
    if register_middleware is None:
        logger.warning("subrosa_code: this runtime has no middleware; the step timeline is off")
        return
    register_middleware("tool_execution", _execution)
    register_hook = getattr(ctx, "register_hook", None)
    if register_hook is not None:
        register_hook("post_llm_call", _turn_ended)
    if _coordinates() is None:
        logger.warning("subrosa_code: loaded without the code service; every call runs untracked")
    else:
        logger.info("subrosa_code: loaded, steps go to the code service")
