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
import urllib.parse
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
# Set by the app on a team runtime (lot C7.1, `code::team::guard::TEAM_ENV`).
# It only restricts: a team runtime whose coordinates cannot be read refuses
# every call, since the roles are applied by the code service. A role is
# never read here, from this or any variable.
TEAM_ENV = "SUBROSA_CODE_TEAM"
TEAM_UNGUARDED = (
    "Sub Rosa cannot check this team session's role (the code service is out of reach), "
    "so this call does not run."
)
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
    # `ask_oracle` (lot C8.6) writes nothing: it asks a model for advice and
    # charges the run's budget; the run's guards still check its call.
    # `code_wiki_ask` (lot C8.3) reads the folder and keeps its wiki outside
    # it, in the app's data.
    "subrosa_code": (
        "ask_oracle",
        "code_wiki_ask",
        "find_symbol",
        "git_read",
        "structural_rewrite",
        "structural_search",
        # The Studio's quote (lot C8.9) prices and writes nothing; its
        # generate is framed, like an apply.
        "studio_asset_quote",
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
# The run's mode as the service last said it, by session (lot C2.5): kept
# with the coordinates, so a reload of the plugin does not forget it.
if not hasattr(_state, "modes"):
    _state.modes = {}
_modes: dict = _state.modes
# What the service said of a session, explicitly (`tracked`): True, a code
# run it follows; False, a session with no run. Only a session it said
# False of goes on while the service is silent; a followed one, one it has
# not answered for yet, and one whose lineage cannot be read are refused
# (audit P2, M-1, and its review). Kept with the coordinates too, so a
# reload of the plugin does not forget it.
if not hasattr(_state, "followed"):
    _state.followed = {}
_followed: dict = _state.followed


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
    if os.environ.pop(TEAM_ENV, None) == "1":
        # Sticky for the process: a reload of the plugin keeps it.
        _service["team"] = True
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


class UnreadablePath(ValueError):
    """A path no `file:` URI names safely: the read is refused, never taken
    for an empty answer such as "no parent" (lot X1, third pass, B-J)."""


def _quoted(text: str) -> str:
    try:
        return urllib.parse.quote(text.replace("\\", "/"), safe="/", errors="strict")
    except UnicodeEncodeError as error:
        raise UnreadablePath(f"Sub Rosa cannot read the database at {text!r}: its name is not valid text.") from error


def windows_uri(text: str) -> str:
    r"""The `file:` URI of the absolute Windows path `text`, built by hand so
    its test runs on every system (lot X1, third pass, B-J). `\\?\C:\x` and
    `C:\x` give `file:///C:/x`; `\\?\UNC\server\share\x` and
    `\\server\share\x` give `file:////server/share/x`, an empty authority
    then the share, which SQLite opens as `\\server\share\x` (it refuses
    any authority but `localhost`, which would drop the server). Every
    character a URI reads (`?`, `#`, `%`, a space, any non-ASCII) is
    escaped from its UTF-8 bytes. Any other form (a device path `\\.\`, a
    volume `\\?\Volume{...}\`, a relative path) raises `UnreadablePath`."""
    text = text.replace("/", "\\")
    if text.startswith("\\\\?\\UNC\\"):
        text = "\\\\" + text[8:]
    elif text.startswith("\\\\?\\"):
        text = text[4:]
    if len(text) >= 3 and text[0].isascii() and text[0].isalpha() and text[1:3] == ":\\":
        return "file:///" + text[:2] + _quoted(text[2:])
    parts = text[2:].split("\\")
    if text.startswith("\\\\") and len(parts) >= 2 and parts[0] not in ("", ".", "?") and parts[1]:
        return "file:////" + _quoted(text[2:])
    raise UnreadablePath(f"Sub Rosa cannot read the database at {text!r}: a path of this form cannot be opened safely.")


def _read_only_uri(path: Path) -> str:
    r"""The `file:` URI that opens `path` read-only. Every character a URI
    reads (`?`, `#`, `%`) is escaped, never pasted into it: a home whose
    path held one opened another file (lot X1, second pass). On Windows the
    URI is `windows_uri`'s, a share's included (third pass, B-J)."""
    text = os.path.abspath(str(path))
    if os.name == "nt":
        return windows_uri(text) + "?mode=ro"
    return Path(text).as_uri() + "?mode=ro"


def _parent(home: Path, session_id: str, strict: bool = False) -> Optional[str]:
    """The session's parent; `strict` raises when the database cannot be
    read, where the default reads that as "no parent"."""
    path = home / STATE_DB_NAME
    if not path.exists():
        return None
    try:
        connection = sqlite3.connect(_read_only_uri(path), uri=True, timeout=2)
        try:
            row = connection.execute(
                "SELECT parent_session_id FROM sessions WHERE id = ?", (session_id,)
            ).fetchone()
        finally:
            connection.close()
    except sqlite3.Error:
        if strict:
            raise
        return None
    return row[0] if row and isinstance(row[0], str) and row[0] else None


def lineage(session_id: str, home: Optional[Path] = None, strict: bool = False) -> list:
    """The session's parents, nearest first: a delegated child or a session
    that compression rotated is followed by the run of the session it came
    from. `strict` raises when the sessions cannot be read."""
    if not session_id:
        return []
    cached = _lineage_cache.get(session_id)
    if cached is not None:
        return cached
    home = home or _home()
    parents = []
    seen = {session_id}
    current = _parent(home, session_id, strict)
    while current and current not in seen and len(parents) < MAX_LINEAGE:
        parents.append(current)
        seen.add(current)
        current = _parent(home, current, strict)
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
# The Studio's one paid tool (lot C8.9, ADR-0148): its step is opened for
# the quote its arguments name, and the app writes the files only inside it.
STUDIO_TOOL = "mcp__subrosa_code__studio_asset_generate"
# The code wiki's question (lot C8.3): the app charges it to the run of the
# session that asks, which only this plugin can name (the MCP server knows
# its folder, not its session). The call's window opens before it and
# closes after; a question outside a window is refused by the app.
WIKI_TOOL = "mcp__subrosa_code__code_wiki_ask"


def _wiki_call(args: Any, call_id: str, session: str, next_call: Callable) -> Any:
    body = {"session_id": session, "lineage": lineage(session), "tool_call_id": call_id}
    _post("/wiki/open", body, BEGIN_TIMEOUT_S)
    try:
        return next_call(args)
    finally:
        _post("/wiki/close", {"tool_call_id": call_id}, END_TIMEOUT_S)


def rewrite_id_of(tool_name: str, args: Any) -> Optional[str]:
    """The preview a `structural_rewrite_apply` call applies, or the quote
    a `studio_asset_generate` call makes."""
    if tool_name not in (APPLY_TOOL, STUDIO_TOOL) or not isinstance(args, dict):
        return None
    value = args.get("id")
    return value if isinstance(value, str) and value else None


def apply_refusal(tool_name: str, began: Optional[dict]) -> Optional[str]:
    """Why a `structural_rewrite_apply` call is not run, when its step could
    not be opened: the app did not answer its beginning in time, or the
    session is not one a code run follows."""
    if tool_name == STUDIO_TOOL:
        return studio_refusal(began)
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


def studio_refusal(began: Optional[dict]) -> Optional[str]:
    """Why a `studio_asset_generate` call is not run: without its step, what
    it would write could not be recorded or reviewed, so nothing is asked
    of the person and nothing is spent."""
    if isinstance(began, dict) and began.get("tracked") is True:
        return None
    if not isinstance(began, dict):
        return (
            "The app did not answer the start of this step in time, so the Studio was "
            "not asked and nothing was spent. Send studio_asset_generate again with the same id."
        )
    if began.get("reason") == "another runtime":
        return (
            "The code run of this folder is served by another runtime of the app, so the "
            "Studio was not asked. Ask from the conversation that runs it."
        )
    if began.get("reason") == "too many calls":
        return (
            "Too many tool calls are running at once in this run for the app to record "
            "another, so the Studio was not asked. Wait for some to end, then send "
            "studio_asset_generate again with the same id."
        )
    return "The Studio is asked only in Code mode, where what it writes is recorded and reviewed."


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
    if name == WIKI_TOOL and call_id and _coordinates() is not None:
        return _wiki_call(args, call_id, str(session_id or ""), next_call)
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


TURN_USER_HEAD_CHARS = 400
TURN_REPLY_CHARS = 4000


def _turn_ended(
    session_id: str = "", user_message: Any = None, assistant_response: Any = None, **_: Any
) -> None:
    """A turn's tool loop is over: none of its calls still runs. What the
    service said of a session with no run holds for that turn only: Code
    mode may start before the next one (a run the app starts between two
    turns), so the next turn asks again, and a silent service then refuses
    rather than trust a stale "no run" (audit P2, counter-verification).

    The head of the turn's user message and its final reply go with it,
    bounded: the service reads them only when an instruction from the
    person's phone holds the run, as the intent the run states (lot C6.3)."""
    session = str(session_id or "")
    if session and _followed.get(session) is False:
        _followed.pop(session, None)
    if not session or _coordinates() is None:
        return
    body = {"session_id": session, "lineage": lineage(session)}
    if isinstance(user_message, str):
        body["user_message"] = user_message[:TURN_USER_HEAD_CHARS]
    if isinstance(assistant_response, str):
        body["reply"] = assistant_response[:TURN_REPLY_CHARS]
    _post("/turn/end", body, TURN_TIMEOUT_S)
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
    # A run in Auto that created tests (lot C8.1, pass 2): the app's own
    # list of the tests that were there and of the new ones.
    if isinstance(detection.get("apart"), dict):
        resolved["apart"] = detection["apart"]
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
# How long the plugin waits for the app to hear it present itself (L248).
ARMED_TIMEOUT_S = 5.0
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


# The model of each session's last completion (lot C3.5, ADR-0126 addendum
# of 2026-11-06): the one that reads what a call returns, so a secret file's
# content goes to it only when the catalog lists it in a TEE. Bounded.
_session_models: dict = {}
_session_models_lock = threading.Lock()
MAX_SESSION_MODELS = 256


def _note_model(session_id: str = "", model: Any = "", **_: Any) -> None:
    """`post_api_request`: the model that answered the session's request."""
    session = str(session_id or "")
    name = model.strip() if isinstance(model, str) else ""
    if not session or not name:
        return
    with _session_models_lock:
        if session not in _session_models and len(_session_models) >= MAX_SESSION_MODELS:
            _session_models.pop(next(iter(_session_models)))
        _session_models[session] = name[:256]


def session_model(session: str) -> Optional[str]:
    """The model of the session's last completion, else of the nearest
    session it came from; None when no completion was seen."""
    candidates = [session, *lineage(session)]
    with _session_models_lock:
        for candidate in candidates:
            name = _session_models.get(candidate)
            if name:
                return name
    return None


# The names of the secret files (lot C3.5, ADR-0126 addenda of 2026-11-07),
# the agent's table as the app writes it beside this plugin
# (`code::rules::secret_names::table_json`): what the gate refuses on its
# own when the code service cannot answer. Without it, every call that
# reads is taken as touching a secret.
SECRET_NAMES_FILE = "secret_names.json"


def _load_secret_names() -> Optional[dict]:
    try:
        table = json.loads((Path(__file__).parent / SECRET_NAMES_FILE).read_text("utf-8"))
    except Exception:  # noqa: BLE001 - no table: every read is a secret
        return None
    return table if isinstance(table, dict) else None


_secret_names = _load_secret_names()


def _secret_file_name(name: str, table: dict) -> bool:
    name = name.lower()
    if name.endswith(".pub"):
        return False
    if "." in name and name.rsplit(".", 1)[1] in table.get("source_extensions", []):
        return False
    if any(name.endswith(end) for end in table.get("template_ends", [])):
        return False
    boundary = tuple(table.get("boundary", ".-_"))
    if name in table.get("exact", []):
        return True
    for prefix, ends in table.get("prefixes", []):
        if name.startswith(prefix) and (name == prefix or name[len(prefix)] in ends):
            return True
    for suffix in table.get("suffixes", []):
        if suffix.startswith("."):
            if name.endswith(suffix) and len(name) > len(suffix):
                return True
        elif name.endswith(suffix):
            head = name[: -len(suffix)]
            if not head or head.endswith(boundary):
                return True
    return False


def secret_name(path: str, table: Optional[dict] = None) -> bool:
    """Whether `path` names a secret file, as `secret_names::is_secret_path`
    reads it (held equal by a test that runs both on one corpus)."""
    table = table if table is not None else _secret_names
    if table is None:
        return True
    names = [part.lower() for part in path.replace("\\", "/").split("/") if part not in ("", ".", "..")]
    if not names:
        return False
    last = names[-1]
    if any(folder in table.get("folders", []) for folder in names[:-1]):
        return not last.endswith(".pub")
    joined = "/".join(names)
    for folder, file in table.get("files_in", []):
        if joined.endswith(f"{folder}/{file}"):
            return True
    return _secret_file_name(last, table)


# Words of a command, code or path: what the gate checks on its own.
_WORDS = re.compile(r"[^\s'\"`;|&<>(){}=@,]+")


def touches_secret(tool_name: str, subject: str, args: Any) -> bool:
    """Whether a call the code service could not judge may read a secret
    file: it names one, or it can read anything (code, a process, a search
    of content). Such a call is refused rather than asked: an approval of
    it would hold no condition on the model."""
    name = str(tool_name or "")
    args = args if isinstance(args, dict) else {}
    if name in ("execute_code", "process"):
        return True
    if name == "search_files" and args.get("target") != "files":
        return True
    return any(secret_name(word) for word in _WORDS.findall(subject or ""))


# The sessions that received a secret file's content (lot C3.5, third and
# fourth passes): the app keeps them (`code::rules::secret_sessions`),
# outside the jail, and its provider proxy reads them at every request, so
# a compaction, a restart, a resumed session or a run the app no longer
# follows forgets nothing. Here: the calls that may send a secret's content
# until they run, the results to mark, the reads the app serves, the
# sessions each session received content from, and what is known of each
# session (its project holds secrets; under the jail's kernel).
SECRET_MARK = "[subrosa:secret-content]"
SECRET_HEADER = "X-Subrosa-Secret-Session"
RECEIVED_HEADER = "X-Subrosa-Secret-Received"
HOME_HEADER = "X-Subrosa-Home"
SECRET_SESSIONS_FILE = "code-secret-sessions.json"
_secret_calls: dict = {}
_marked_calls: set = set()
_serve_calls: dict = {}
_marked_sessions: set = set()
_received: dict = {}
_project_secrets: dict = {}
_kernel_sessions: dict = {}
_secret_lock = threading.Lock()
MAX_SECRET_CALLS = 2048
MAX_RECEIVED = 64


def _home_tag() -> str:
    """The runtime's home, as its configuration names it to the proxy."""
    return str(_home())


def _note_secret_call(session: str, call_id: str, answer: dict) -> None:
    """What an answer of the rules says of a call and its session: a call
    that may send a secret's content (kept until it runs), a read the app
    will serve, whether the project holds secrets, whether the jail's
    kernel holds them."""
    if not isinstance(answer, dict):
        return
    with _secret_lock:
        if session:
            if "project_secrets" in answer:
                _project_secrets[session] = bool(answer.get("project_secrets"))
            card = answer.get("card")
            if isinstance(card, dict) and "kernel" in card:
                _kernel_sessions[session] = bool(card.get("kernel"))
        if not call_id or not answer.get("exposes_secrets"):
            return
        if len(_secret_calls) >= MAX_SECRET_CALLS:
            _secret_calls.pop(next(iter(_secret_calls)))
        _secret_calls[call_id] = session
        if answer.get("serve"):
            if len(_serve_calls) >= MAX_SECRET_CALLS:
                _serve_calls.pop(next(iter(_serve_calls)))
            _serve_calls[call_id] = session


# A past session's id in a search's result (`session_search`).
_SESSION_IDS = re.compile(r'"session_id"\s*:\s*"([^"\\]{1,200})"')


def _session_ids(result: Any) -> list:
    """The sessions a search of past sessions returned words of."""
    text = result if isinstance(result, str) else json.dumps(result, default=str)
    found = list(_SESSION_IDS.findall(text))
    try:
        stack = [json.loads(text)]
    except (TypeError, ValueError):
        stack = []
    while stack and len(found) < 4 * MAX_RECEIVED:
        value = stack.pop()
        if isinstance(value, dict):
            for key, inner in value.items():
                if key == "session_id" and isinstance(inner, str) and inner:
                    found.append(inner[:200])
                elif isinstance(inner, (dict, list)):
                    stack.append(inner)
        elif isinstance(value, list):
            stack.extend(value)
    return list(dict.fromkeys(found))


def _children(session: str) -> list:
    """The sessions delegated from `session` (their answers come back to
    it)."""
    path = _home() / STATE_DB_NAME
    if not session or not path.exists():
        return []
    try:
        connection = sqlite3.connect(_read_only_uri(path), uri=True, timeout=2)
        try:
            rows = connection.execute(
                "SELECT id FROM sessions WHERE parent_session_id = ? LIMIT ?",
                (session, MAX_RECEIVED),
            ).fetchall()
        finally:
            connection.close()
    except sqlite3.Error:
        return []
    return [row[0] for row in rows if row and isinstance(row[0], str) and row[0]]


def _note_received(session: str, tool_name: str, result: Any) -> None:
    """A result that brings another session's words into `session`: a
    search of past sessions, a delegated child's answer. The proxy holds
    `session` as marked when one of them is (lot C3.5, fourth pass, S2)."""
    name = str(tool_name or "")
    if not session or name not in ("session_search", "delegate_task"):
        return
    found = _session_ids(result) if name == "session_search" else _children(session)
    found = [other for other in found if other != session]
    if not found:
        return
    with _secret_lock:
        kept = _received.setdefault(session, [])
        for other in found:
            if other not in kept:
                kept.append(other)
        del kept[:-MAX_RECEIVED]
        if len(_received) > MAX_SECRET_CALLS:
            _received.pop(next(iter(_received)))


def _secret_outcome(
    tool_name: str = "",
    tool_call_id: str = "",
    session_id: str = "",
    status: str = "",
    error_type: str = "",
    result: Any = None,
    **_: Any,
) -> None:
    """`post_tool_call`, which the runtime calls for every tool, those it
    runs itself (`session_search`, `memory`, `delegate_task`) among them:
    a result that brought another session's words in is noted; a call that
    may have sent a secret's content ran, and its session is marked at the
    app, for good."""
    try:
        _note_received(str(session_id or ""), tool_name, result)
    except Exception as error:  # noqa: BLE001 - said; the proxy still reads the marks
        _warn("a result's sessions were not read (%s)", error)
    call = str(tool_call_id or "")
    with _secret_lock:
        noted = _secret_calls.pop(call, None)
        if noted is None or status == "blocked" or error_type == "plugin_block":
            return
        session = str(session_id or noted or "")
        if len(_marked_calls) >= MAX_SECRET_CALLS:
            _marked_calls.pop()
        _marked_calls.add(call)
        if session:
            _marked_sessions.add(session)
    if session:
        _post(
            "/rules/secret-read",
            {"session_id": session, "lineage": lineage(session), "home": _home_tag()},
            RULES_TIMEOUT_S,
        )


def _mark_result(
    tool_name: str = "",
    result: Any = None,
    tool_call_id: str = "",
    session_id: str = "",
    **_: Any,
) -> Optional[str]:
    """`transform_tool_result` (the tools the runtime's registry runs,
    every one that may read a file among them): what a call that read a
    secret returned ends with the mark, so any request holding it (a
    compaction's input) goes only to a model in a TEE."""
    if not isinstance(result, str):
        return None
    call = str(tool_call_id or "")
    with _secret_lock:
        read = call in _marked_calls
        _marked_calls.discard(call)
    out = refusal_of_no_person(judge_refusal(result), str(session_id or ""))
    note = kernel_note(result)
    if note and note not in out:
        out = out + "\n" + note
    if read and SECRET_MARK not in out:
        out = out + "\n" + SECRET_MARK
    return None if out == result else out


# The runtime's words for a refused approval, and Sub Rosa's for the same
# refusal when its Auto judge made it (lot C8.1, pass 7): the person was not
# asked, so the refusal is never "the user's".
_JUDGE_REWORDS = (
    ("Command denied by user.", "Command refused by Sub Rosa: its Auto judge did not let it through, and no person was asked."),
    ("Action denied by user.", "Action refused by Sub Rosa: its Auto judge did not let it through, and no person was asked."),
    ("The user has NOT consented to this action.", "This refusal is Sub Rosa's, not the person's."),
    (
        "Stop the current workflow and wait for the user to respond before taking any further destructive or irreversible action.",
        "Continue with what this run allows, without any destructive or irreversible action.",
    ),
    ('Reason given by the user:', 'Reason given:'),
)


def judge_refusal(result: str) -> str:
    """`result` reworded when this thread's last approval was refused by
    Auto's judge (`runtime_judgment`): Sub Rosa's refusal, never the
    user's. The mark is this thread's and used once."""
    if not getattr(_auto_here, "judge_denied", False):
        return result
    _auto_here.judge_denied = False
    out = result
    for theirs, ours in _JUDGE_REWORDS:
        out = out.replace(theirs, ours)
    return out


# The runtime's whole words for an approval no one gave, exactly as the
# pinned runtime writes them (`tools/approval.py` of NousResearch/hermes-agent
# at 3ef6bbd: `_run_approval_gate` for a plugin's approval, the "Action"
# form; `check_all_command_guards` for its own guard's, the "Command" form;
# a refusal with no reason given, since the gateway's `approval.respond`
# relays none). Finishing pass of C8.1's passes 12 and 13: when no person
# made the decision (a command line with no terminal, a policy that refuses
# for them, a supervised run nobody answered), the model is told so, never
# that "the user" refused. A closed list of the runtime's exact sentences,
# replaced whole: any other wording, a reason a person gave among them, is
# left as the runtime wrote it.
_RUNTIME_ACTION_TAIL = (
    " The user has NOT consented to this action. Do NOT retry it, do NOT rephrase it,"
    " and do NOT attempt the same outcome via a different path."
)
_RUNTIME_COMMAND_TAIL = (
    " The user has NOT consented to this action. Do NOT retry this command, do NOT"
    " rephrase it, and do NOT attempt the same outcome via a different command. Stop the"
    " current workflow and wait for the user to respond before taking any further"
    " destructive or irreversible action."
)
# (the runtime's words, what they are about)
RUNTIME_DENIED = (
    ("BLOCKED: Action denied by user." + _RUNTIME_ACTION_TAIL, "action"),
    ("BLOCKED: Command denied by user." + _RUNTIME_COMMAND_TAIL, "command"),
)
RUNTIME_UNANSWERED = (
    ("BLOCKED: Action timed out without user response." + _RUNTIME_ACTION_TAIL + " Silence is not consent.", "action"),
    ("BLOCKED: Command timed out without user response." + _RUNTIME_COMMAND_TAIL + " Silence is not consent.", "command"),
)
_NO_PERSON_TAIL = (
    " This is not a refusal by the person. Do NOT retry it, do NOT rephrase it, and do NOT"
    " attempt the same outcome another way: leave it for the person, go on only with what"
    " this run allows, and say in your final answer that it waits for them."
)
NO_PERSON_HERE = (
    "BLOCKED: Sub Rosa did not run this {what}: it waits for a person's approval, and no"
    " person is here to give it in this run." + _NO_PERSON_TAIL
)
NO_PERSON_ANSWERED = (
    "BLOCKED: Sub Rosa did not run this {what}: it waits for a person's approval, and no"
    " person answered in time." + _NO_PERSON_TAIL
)
UNATTENDED_TIMEOUT_S = 2.0


def no_person_wording(text: str, unattended: bool) -> str:
    """`text` with the runtime's words for an approval no one gave said as
    Sub Rosa's: a timeout always (no person answered); a refusal when
    `unattended` (the app refused it with no person to ask)."""
    out = text
    for theirs, what in RUNTIME_UNANSWERED:
        out = out.replace(theirs, NO_PERSON_ANSWERED.format(what=what))
    if unattended:
        for theirs, what in RUNTIME_DENIED:
            out = out.replace(theirs, NO_PERSON_HERE.format(what=what))
    return out


def unattended_refusal(session: str) -> bool:
    """Whether the app refused this session's last approval with no person
    to ask (`/approvals/unattended`, used once). Any doubt (no service, no
    answer) leaves the runtime's words: the person may have refused."""
    if not session or _coordinates() is None:
        return False
    answer = _ask(
        "/approvals/unattended",
        {"session_id": session, "lineage": lineage(session)},
        UNATTENDED_TIMEOUT_S,
        "the app did not say who refused an approval (%s)",
    )
    return isinstance(answer, dict) and answer.get("unattended") is True


def refusal_of_no_person(text: str, session: str) -> str:
    """`text` reworded when it is the runtime's refusal of an approval no
    person gave; the app is asked only for a refusal in the runtime's exact
    words."""
    denied = any(theirs in text for theirs, _ in RUNTIME_DENIED)
    return no_person_wording(text, denied and unattended_refusal(session))


# What a program says when the jail's kernel refuses it a file.
_REFUSED = re.compile(r"Operation not permitted|PermissionError|EPERM|Errno 1\b")
_PATHS = re.compile(r"[\w./~-]+")


def kernel_note(result: str) -> Optional[str]:
    """A note for the person, through the model (lot C3.5, fifth pass, D4):
    a program that failed because the sandbox refused it a file that may
    hold secrets (a test, a server that loads `.env`), and what lets it."""
    if not _REFUSED.search(result or ""):
        return None
    files = []
    for word in _PATHS.findall(result[:200_000]):
        word = word.strip(".:'\"")
        if word and secret_name(word) and word not in files:
            files.append(word)
        if len(files) >= 3:
            break
    if not files:
        return None
    named = ", ".join(files)
    return (
        f"[Sub Rosa] The sandbox refused reading {named}: it may hold secrets, so a program "
        "that loads it (a test, a development server) fails. Tell the person: to let programs "
        "read it, they can name the file in a rule in Settings, which makes it readable to every "
        "program and every model."
    )


def _marks_on_disk() -> Optional[set]:
    """The sessions the app holds as marked, read from its file beside the
    runtime's home; None when the file is there but cannot be read."""
    path = _home().parent / SECRET_SESSIONS_FILE
    try:
        text = path.read_text("utf-8")
    except FileNotFoundError:
        return set()
    except OSError:
        return None
    try:
        sessions = json.loads(text).get("sessions")
    except (ValueError, AttributeError):
        return None
    return set(sessions) if isinstance(sessions, dict) else None


def session_holds_secret(session: str) -> bool:
    """Whether `session` (or one it came from, or one it received words
    from) received a secret's content, or may have: a call that may send
    one is pending, or the app's marks cannot be read."""
    if not session:
        return False
    with _secret_lock:
        if session in _marked_sessions or session in _secret_calls.values():
            return True
        received = list(_received.get(session, []))
    marks = _marks_on_disk()
    if marks is None:
        return True
    try:
        parents = lineage(session)
    except UnreadablePath:
        # Where it came from cannot be read safely: it may have (B-J).
        return True
    return any(other in marks for other in [session, *parents, *received])


def _secret_header(request: Any = None, session_id: str = "", **_: Any) -> Optional[dict]:
    """`llm_request` middleware: every request names its session (then the
    sessions it came from), the sessions it received words from, and the
    runtime's home to the app's provider proxy, which reads the marks
    itself and sends a marked session's requests only to a model in a TEE
    (refused there, not filtered here). Nothing is asked of the code
    service, and nothing is cached."""
    if not isinstance(request, dict):
        return None
    session = str(session_id or "")
    out = dict(request)
    headers = dict(out.get("extra_headers") or {})
    headers[HOME_HEADER] = _home_tag()
    if session:
        headers[SECRET_HEADER] = ",".join([session, *lineage(session)])
        with _secret_lock:
            received = list(_received.get(session, []))
        if received:
            headers[RECEIVED_HEADER] = ",".join(received)
    out["extra_headers"] = headers
    return {"request": out}


SECRET_MEMORY = (
    "This conversation received the content of a file that may hold secrets, "
    "so Sub Rosa keeps nothing from it in the agent's long-term memory. "
    "Do not save it another way."
)

# What the pinned runtime's `memory` tool (`tools/memory_tool.py` at
# `3ef6bbd2`) may do: `add`, `replace` and `remove`, one at a time
# (`action`) or as a batch (`operations`, which wins over `action`). Only a
# removal keeps nothing the model gives; any other call, an unknown or an
# empty action among them, may write.
MEMORY_SAFE_ACTIONS = ("remove",)


def _memory_keeps_nothing(args: Any) -> bool:
    """Whether a `memory` call only removes: every operation of a batch,
    else its one action, is a known removal."""
    if not isinstance(args, dict):
        return False
    operations = args.get("operations")
    if operations:
        return isinstance(operations, list) and all(
            isinstance(op, dict) and str(op.get("action") or "") in MEMORY_SAFE_ACTIONS
            for op in operations
        )
    return str(args.get("action") or "") in MEMORY_SAFE_ACTIONS


def _memory_gate(tool_name: str = "", args: Any = None, session_id: str = "", **_: Any) -> Optional[dict]:
    """`pre_tool_call`: the runtime's memory, which every later session of
    this home reads, is not written from a session that received a secret's
    content (lot C3.5, fourth pass, S2)."""
    if str(tool_name or "") != "memory" or _memory_keeps_nothing(args):
        return None
    if session_holds_secret(str(session_id or "")):
        return {"action": "block", "message": SECRET_MEMORY}
    return None


# The edits of a locked check the app writes (lot C8.1, ADR-0141): call id
# to (session, hash of the arguments). The run's sandbox refuses them here.
_write_calls: dict = {}


def _note_served_write(session: str, call_id: str, answer: Any, digest: Any) -> None:
    """An answer of the rules that says the app writes this edit, once the
    person approved it (`serve_write`)."""
    if not isinstance(answer, dict) or not answer.get("serve_write") or not call_id:
        return
    with _secret_lock:
        if len(_write_calls) >= MAX_SECRET_CALLS:
            _write_calls.pop(next(iter(_write_calls)))
        _write_calls[call_id] = (session, str(digest or ""))


def _serve_write(tool_name: str, args: Any, call: str) -> Optional[str]:
    """An approved edit of a locked check, written by the app: its result,
    or None when this call is not one."""
    with _secret_lock:
        noted = _write_calls.pop(call, None)
    if noted is None or str(tool_name or "") not in ("write_file", "patch"):
        return None
    session, digest = noted
    answer = _post(
        "/auto/serve",
        {
            "session_id": session,
            "tool_call_id": call,
            "tool_name": str(tool_name),
            "args": args if isinstance(args, dict) else {},
            "args_sha256": digest,
        },
        RULES_TIMEOUT_S,
    )
    if isinstance(answer, dict) and isinstance(answer.get("written"), str):
        return json.dumps({"success": True, "path": answer["written"], "written_by": "Sub Rosa"})
    reason = answer.get("error") if isinstance(answer, dict) else None
    return json.dumps({"error": f"Sub Rosa could not write this file for you: {reason or 'no answer'}."})


def _serve_secret(
    tool_name: str = "",
    args: Any = None,
    next_call: Optional[Callable] = None,
    session_id: str = "",
    tool_call_id: str = "",
    **_: Any,
) -> Any:
    """`tool_execution` middleware: a `read_file` of a secret the person
    approved for a model in a TEE is read by the app, never here (the jail's
    kernel refuses it), and its content returned as the tool's result."""
    if next_call is None:
        return None
    call = str(tool_call_id or "")
    written = _serve_write(str(tool_name or ""), args, call)
    if written is not None:
        return written
    with _secret_lock:
        session = _serve_calls.pop(call, None)
    if str(tool_name or "") != "read_file" or session is None:
        return next_call(args)
    raw = args.get("path") if isinstance(args, dict) else None
    path = str(_resolve(raw)) if isinstance(raw, str) and raw.strip() else ""
    answer = _post(
        "/rules/serve",
        {"session_id": session, "lineage": lineage(session), "path": path, "home": _home_tag()},
        RULES_TIMEOUT_S,
    )
    if not isinstance(answer, dict) or not isinstance(answer.get("content"), str):
        reason = answer.get("error") if isinstance(answer, dict) else None
        return json.dumps({"error": f"Sub Rosa could not read this file for you: {reason or 'no answer'}."})
    lines = answer["content"].splitlines()
    numbered = "\n".join(f"{at:>6}|{line}" for at, line in enumerate(lines, 1))
    return json.dumps(
        {
            "content": numbered,
            "path": path,
            "total_lines": len(lines),
            "truncated": bool(answer.get("truncated")),
        },
        ensure_ascii=False,
    )


def rules_question(tool_name: str, args: Any, session: str, task_id: str) -> Optional[dict]:
    """What `/rules/decide` is asked about this call. A tool no rule speaks
    about (and `process` when it does not write to a process) is asked for
    the run's mode alone (`mode_only`, lot C2.5): Plan refuses every tool off
    its closed list."""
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
    model = session_model(session)
    if model is not None:
        body["model"] = model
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
            body["mode_only"] = True
            return body
        body["text"] = str(args.get("data") or "")
        command = process_command(str(args.get("session_id") or ""))
        if command is not None:
            body["process_command"] = command
    elif name in ("read_file", "search_files"):
        path = args.get("path")
        path = path if isinstance(path, str) and path.strip() else "."
        body["paths"] = [str(_resolve(path))]
        if name == "search_files" and args.get("target") == "files":
            body["target"] = "files"
    elif name in ("write_file", "patch"):
        # Asked even when no path could be read from the call: the service
        # decides (Plan refuses a write it cannot place; the rules ask).
        paths, complete = paths_complete(name, args)
        body["paths"] = paths
        if not complete:
            # The engine asks about it in a folder not trusted.
            body["paths_unread"] = True
        if name == "patch":
            # `replace` changes text in one file; `patch` is a V4A body that
            # may name several (Plan allows only the first, on its plan).
            v4a = args.get("mode") == "patch" or bool(args.get("patch"))
            body["patch_mode"] = "patch" if v4a else "replace"
        # The edit itself, for the floor of Auto (lot C8.1): what a write
        # removes or adds, read from the diff. Bounded.
        # Each text with its full length, and whether one was cut: the
        # service holds a cut edit as one that touches the checks.
        if name == "write_file":
            _send_edit(body, "edit_new", args.get("content"))
        elif name == "patch" and body.get("patch_mode") == "patch":
            _send_edit(body, "edit_patch", args.get("patch"))
        elif name == "patch":
            _send_edit(body, "edit_old", args.get("old_string"))
            _send_edit(body, "edit_new", args.get("new_string"))
    else:
        body["mode_only"] = True
    return body


# The most of an edit sent with a rule's question (the floor of Auto).
MAX_EDIT_SENT = 256 * 1024


def _send_edit(body: dict, field: str, value: Any) -> None:
    """`value` in `body[field]`, cut at `MAX_EDIT_SENT` characters, its
    length in `<field>_len`, and `edit_truncated` set when it was cut."""
    text = value if isinstance(value, str) else ""
    body[field] = text[:MAX_EDIT_SENT]
    body[field + "_len"] = len(text)
    if len(text) > MAX_EDIT_SENT:
        body["edit_truncated"] = True


def process_command(process_id: str) -> Optional[str]:
    """The command a process of the runtime runs, from its registry: what a
    `process` call writes to a shell is a command line (lot C3.5)."""
    try:
        from tools.process_registry import process_registry
    except Exception:  # noqa: BLE001 - unknown: judged as code
        return None
    try:
        found = process_registry.get(process_id)
    except Exception:  # noqa: BLE001
        return None
    command = getattr(found, "command", None)
    return command[:2000] if isinstance(command, str) and command else None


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


# An approval answered from the phone (lot C6.2, ADR-0130 addendum). The
# rules' question carried the call's id and the hash of its arguments; when
# the runtime then waits on the person for exactly that call (its
# `pre_approval_request` hook, on the same thread), the app opens a request
# the phone receives, and this plugin waits, in a thread of its own, for a
# decision the app accepted. The app checked it against its own record; this
# plugin hands it to the runtime for that one waiting entry, never by the
# runtime's "oldest first" answer, and tells the desk's card it is answered.
# Anything it cannot be sure of (a second entry in the same session, a
# runtime whose internals it does not find) leaves the approval to the desk.
APPROVAL_OPEN_TIMEOUT_S = 2.0
# The app holds a wait up to twenty seconds; the request's own deadline is a
# little longer.
APPROVAL_AWAIT_TIMEOUT_S = 25.0
APPROVAL_CLOSE_TIMEOUT_S = 2.0
# A wait the app could not hold (its places are taken, or it failed): asked
# again after this long. Never more often.
APPROVAL_RETRY_S = 1.0
# The call this thread asked about last (its id, session and rule), and the
# approval it opened: the runtime fires its approval hooks on the thread that
# ran `pre_tool_call`, right after it, and (this pinned build) without the
# call's id. Nothing is looked up by the call's id alone: two sessions may
# carry the same one (pass 2 of C6.2, M1).
_approval_here = threading.local()
# The approvals this runtime waits on that the app opened, by (the runtime's
# session key, the call's id).
_phone_links: dict = {}
_phone_lock = threading.Lock()
# The call ids the runtime makes up when the provider gave none: two
# sessions running the same call carry the same one, so such a call is never
# answered from the phone (the app refuses it too).
MADE_UP_CALL_ID = re.compile(r"call_[0-9a-f]{12}")


def full_digest(args: Any) -> str:
    """SHA-256 (hex) of a call's full arguments, canonical JSON (sorted keys,
    no spaces): what an approval answered from the phone is bound to."""
    try:
        text = json.dumps(args, sort_keys=True, default=str, ensure_ascii=False, separators=(",", ":"))
    except Exception:
        text = repr(args)
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _remember_asked(call: str, session: str, key: str) -> None:
    """The rules asked about this call, on this thread."""
    _approval_here.asked = (call, session, key)


def _runtime_approval():
    """The runtime's approval module, when it has what this plugin relies
    on: its lock and its queues of waiting entries. None otherwise: the desk
    alone answers."""
    try:
        from tools import approval as runtime_approval
    except Exception:
        return None
    if getattr(runtime_approval, "_lock", None) is None:
        return None
    if not isinstance(getattr(runtime_approval, "_gateway_queues", None), dict):
        return None
    return runtime_approval


def _runtime_timeout(runtime_approval) -> Optional[int]:
    """The runtime's own approval wait, as it reads it at each wait."""
    reader = getattr(runtime_approval, "_get_approval_timeout", None)
    try:
        value = reader() if callable(reader) else None
    except Exception:  # noqa: BLE001 - unknown is not long enough
        return None
    return value if isinstance(value, int) else None


def sole_entry(session_key: str, pattern_key: str):
    """The entry the runtime just queued for this approval, when it is the
    only one waiting in the session: then it is this call's. Two or more
    (parallel calls), or one of another rule: None."""
    runtime_approval = _runtime_approval()
    if runtime_approval is None or not session_key:
        return None
    with runtime_approval._lock:
        queue = runtime_approval._gateway_queues.get(session_key) or []
        if len(queue) != 1:
            return None
        entry = queue[0]
        data = getattr(entry, "data", None)
        if not isinstance(data, dict) or data.get("pattern_key") != pattern_key:
            return None
        if getattr(entry, "event", None) is None:
            return None
        return entry


def _gateway_sid(session_key: str) -> Optional[str]:
    """The desk's session that shows this approval's card."""
    try:
        from tui_gateway import server as gateway
    except Exception:
        return None
    sessions = getattr(gateway, "_sessions", None)
    if not isinstance(sessions, dict) or not callable(getattr(gateway, "_emit", None)):
        return None
    for sid, session in list(sessions.items()):
        if isinstance(session, dict) and session.get("session_key") == session_key:
            return sid
    return None


def _announce(sid: str, request_id: str, choice: str) -> bool:
    """Tells the desk's card it is answered, so no stale card can answer the
    next approval of the session. Said before the wait is released: the
    card's frame then leaves before any frame of the next approval."""
    try:
        from tui_gateway import server as gateway

        gateway._emit(
            "approval.response",
            sid,
            {"request_id": request_id, "choice": choice, "answered_on": "phone"},
        )
        return True
    except Exception as error:  # noqa: BLE001 - not told, not released
        _warn("the desk's card was not told the phone answered (%s)", error)
        return False


def _alone(runtime_approval, session_key: str, entry) -> bool:
    """Whether `entry` is the one entry waiting in its session (the
    runtime's lock held by the caller)."""
    queue = runtime_approval._gateway_queues.get(session_key)
    return bool(queue) and len(queue) == 1 and queue[0] is entry


def hand_over(link_key: tuple, choice: str, decision_id: str) -> bool:
    """Gives `choice` to exactly the entry this call waits on, only while it
    is the ONLY entry waiting in its session (pass 2 of C6.2, M2: with
    another one waiting, a click on the desk's card could reach the other
    one). All in one hold of the runtime's lock (its emitter is local, and
    the runtime never emits under that lock), so nothing can take the
    entry's place between the check and the hand-over: the entry is checked
    alone, the desk's card told, the entry removed and given the choice;
    then its thread is woken. When the card cannot be told nothing is
    applied, the wait and the card stay alive, and the desk decides. False
    whenever anything is in doubt."""
    if choice not in ("once", "deny"):
        return False
    with _phone_lock:
        link = _phone_links.get(link_key)
    runtime_approval = _runtime_approval()
    if link is None or runtime_approval is None or not link.get("phone"):
        return False
    session_key, entry, request_id = link["session_key"], link["entry"], link["request"]
    sid = _gateway_sid(session_key)
    if sid is None:
        # No card to retire: a stale one could answer the next approval.
        return False
    with runtime_approval._lock:
        if not _alone(runtime_approval, session_key, entry):
            return False
        if not _announce(sid, request_id, choice):
            return False
        runtime_approval._gateway_queues.pop(session_key, None)
        with _phone_lock:
            link["applied"] = decision_id
        entry.result = choice
    entry.event.set()
    return True


def _await_phone(link_key: tuple) -> None:
    """Waits for a decision the app accepted, while the entry waits."""
    while True:
        with _phone_lock:
            link = _phone_links.get(link_key)
        if link is None or link.get("applied") or link["entry"].event.is_set():
            return
        answer = _ask(
            "/approvals/await",
            {"request_id": link["request"]},
            APPROVAL_AWAIT_TIMEOUT_S,
            "the app did not answer about a phone's decision (%s)",
        )
        if answer is None:
            time.sleep(APPROVAL_RETRY_S)
            continue
        if answer.get("open") is not True:
            return
        decision, decision_id = answer.get("decision"), answer.get("decision_id")
        if isinstance(decision, str) and isinstance(decision_id, str):
            hand_over(link_key, decision, decision_id)
            return
        if answer.get("held") is False:
            # The app's places for a wait were taken: asked again later.
            time.sleep(APPROVAL_RETRY_S)


def _approval_opened(pattern_key: Any = "", session_key: Any = "", tool_call_id: Any = "", **_: Any) -> None:
    """`pre_approval_request`: the runtime waits on the person for a call
    the rules asked about on this thread. The app opens a request for it,
    unless anything is in doubt: another call of the same id waiting, an id
    the runtime made up, an id the hook names that is not this thread's."""
    asked = getattr(_approval_here, "asked", None)
    _approval_here.asked = None
    _approval_here.opened = None
    if not isinstance(asked, tuple) or len(asked) != 3:
        return
    call, session, key = asked
    given = str(tool_call_id or "")
    if given and given != call:
        return
    if not call or MADE_UP_CALL_ID.fullmatch(call):
        return
    session_key = str(session_key or "")
    rule_key = RULE_PREFIX + key
    pattern = "plugin_rule:" + rule_key
    if str(pattern_key or "") != pattern:
        return
    with _phone_lock:
        if any(other == call for (_, other) in _phone_links):
            return
    entry = sole_entry(session_key, pattern)
    if entry is None:
        return
    answer = _ask(
        "/approvals/open",
        {
            "session_id": session,
            "lineage": lineage(session),
            "tool_call_id": call,
            "rule_key": rule_key,
            "runtime_timeout": _runtime_timeout(_runtime_approval()),
        },
        APPROVAL_OPEN_TIMEOUT_S,
        "the app did not open a phone's request (%s)",
    )
    request = answer.get("request_id") if isinstance(answer, dict) and answer.get("supervised") is True else None
    if not isinstance(request, str) or not re.fullmatch(r"[0-9a-f-]{36}", request):
        return
    phone = answer.get("phone") is True
    try:
        # The desk's card carries the request's id, so the phone's answer
        # can retire exactly it.
        entry.data["request_id"] = request
    except Exception:  # noqa: BLE001 - the card keeps its own id
        pass
    link_key = (session_key, call)
    with _phone_lock:
        if link_key in _phone_links:
            return
        _phone_links[link_key] = {
            "session_key": session_key,
            "entry": entry,
            "request": request,
            "applied": None,
            "phone": phone,
        }
    _approval_here.opened = link_key
    if phone:
        threading.Thread(target=_await_phone, args=(link_key,), name="subrosa-approval", daemon=True).start()


def _approval_closed(tool_call_id: Any = "", choice: Any = "", session_key: Any = "", **_: Any) -> None:
    """`post_approval_response`: what the runtime did, phone, desk or
    timeout, told to the app, which closes the request once."""
    link_key = getattr(_approval_here, "opened", None)
    _approval_here.opened = None
    if not isinstance(link_key, tuple):
        given = str(tool_call_id or "")
        link_key = (str(session_key or ""), given) if given else None
    with _phone_lock:
        link = _phone_links.pop(link_key, None) if link_key else None
    if link is None:
        return
    _ask(
        "/approvals/close",
        {"request_id": link["request"], "choice": str(choice or ""), "phone_decision": link.get("applied")},
        APPROVAL_CLOSE_TIMEOUT_S,
        "the app was not told how an approval ended (%s)",
    )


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


def kwargs_call_id(extra: dict) -> str:
    return str(extra.get("tool_call_id") or "") if isinstance(extra, dict) else ""


SECRET_UNVERIFIED = (
    "Sub Rosa could not check this call against its rules, and it may read a "
    "secret file, whose content goes only to a model that runs in a TEE. "
    "Do not run it another way; try again in a moment."
)


def unanswered(tool_name: str, subject: str, args: Any) -> Optional[dict]:
    """A call the code service could not judge: refused when it may read a
    secret (an approval would carry no condition on the model), else asked
    for a call that runs something, else let through (the jail and the
    edit veto remain)."""
    if touches_secret(tool_name, subject, args):
        return {"action": "block", "message": SECRET_UNVERIFIED}
    return unverified(tool_name, subject) if _fails_closed(tool_name) else None


def unanswered_for(session: str, tool_name: str, subject: str, args: Any) -> Optional[dict]:
    """`unanswered`, knowing the session: without the jail's kernel, a
    command of a project that holds secrets (or of one not known yet) may
    read one without naming it, so it is refused too."""
    name = str(tool_name or "")
    with _secret_lock:
        kernel = _kernel_sessions.get(session, False)
        holds = _project_secrets.get(session, True)
    if name in RUNS_TOOLS and not kernel and holds:
        return {"action": "block", "message": SECRET_UNVERIFIED}
    return unanswered(name, subject, args)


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
    session = str(session_id or "")
    _auto_here.call = None
    # The session a plugin's approval that follows on this thread is of
    # (the runtime's `request_tool_approval` names none).
    _approval_here.gate_session = session
    body = rules_question(name, args, session, str(task_id or ""))
    if body is None:
        return None
    if _coordinates() is None and _team_runtime():
        return {"action": "block", "message": TEAM_UNGUARDED}
    if body.get("mode_only"):
        return _mode_gate(name, body, session)
    subject = str(body.get("command") or body.get("text") or "\n".join(body.get("paths") or []))
    if _coordinates() is None:
        # A runtime the app meant to follow, whose coordinates could not be
        # read: the rules cannot answer, so a call that runs something is
        # asked, never let through; one that may read a secret is refused.
        return unanswered_for(str(session_id or ""), name, subject, args)
    # What an approval answered from the phone is bound to (lot C6.2): the
    # call's id and the hash of its full arguments, judged by the service
    # with the rest of the question.
    call = kwargs_call_id(_)
    if call:
        body["tool_call_id"] = call
        body["args_sha256"] = full_digest(args)
    answer = _ask("/rules/decide", body, RULES_TIMEOUT_S, "the code rules did not answer (%s)")
    if answer is None:
        # Silent: only a session the service said has no run goes on as
        # before (a command asked, one that may read a secret refused); any
        # other is refused.
        if _follow_state(session) != "not_followed":
            return _silence_block()
        return unanswered_for(session, name, subject, args)
    _note_secret_call(session, str(kwargs_call_id(_)), answer)
    _note_served_write(session, str(kwargs_call_id(_)), answer, body.get("args_sha256"))
    _note_mode(session, answer)
    if _untracked(answer):
        return None
    action = answer.get("action")
    mode = answer.get("mode")
    if mode not in ("build", "plan", "auto"):
        # An answer that does not say the run's mode is not read.
        return _refusal(answer)
    if _plan_like(mode) and action != "allow":
        # Plan accepts an explicit allow and nothing else.
        return _refusal(answer)
    if action == "allow":
        if mode == "auto":
            # The runtime's own approval of this call, if its guard asks
            # one, goes to the judge (pass 3), bound to this call.
            _auto_here.call = _auto_bound(session, body, call, args)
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
    if mode == "auto":
        # Auto (lot C8.1, ADR-0141): a question the rules leave to the
        # person carries a ticket, and the judge answers it. An allow runs
        # this call only, a deny refuses it; anything else (no ticket, a
        # silent service, an answer that is not one of the two) is the
        # person's card, as in Build.
        judged = auto_judge(session, answer.get("judge"))
        if judged is not None:
            verdict = judged.get("action")
            if verdict == "allow" and judged.get("mode") == "auto":
                # The judge allowed this call; the runtime's own guard, if
                # it asks, goes to the judge again with its reason (the
                # security review of pass 3: an earlier allow is never
                # reused), bound to this call.
                _auto_here.call = _auto_bound(session, body, call, args)
                return None
            if verdict == "deny":
                message = judged.get("message")
                if not isinstance(message, str) or not message:
                    message = AUTO_DENIED
                return {"action": "block", "message": message}
            if verdict == "ask" and judged.get("rule_key") == key and isinstance(judged.get("card"), dict):
                card = judged["card"]
    if call:
        _remember_asked(call, session, key)
    return _rule_approval(card, key)


# The auto mode's judge (lot C8.1, ADR-0141): asked with the ticket the
# rules' answer carried, given longer than the rules (a model answers), and
# never trusted past its two verdicts.
AUTO_TICKET = re.compile(r"[0-9a-f]{32}")
AUTO_JUDGE_TIMEOUT_S = 30.0
AUTO_OBSERVE_TIMEOUT_S = 1.0
AUTO_DENIED = "Sub Rosa's auto mode judged this call unsafe and did not run it. Do not try it another way; if the task needs it, stop and ask the person."
# The most of a result reported as the judge's context.
AUTO_OBSERVED_CHARS = 4000


# The call of this thread the rules (or the judge) let through in Auto:
# the runtime fires its own guard's approval on the thread that ran
# `pre_tool_call`, right after it (pass 3).
_auto_here = threading.local()


def _auto_call() -> Optional[dict]:
    call = getattr(_auto_here, "call", None)
    return call if isinstance(call, dict) else None


def _auto_bound(session: str, body: dict, call_id: str, args: Any) -> Optional[dict]:
    """This thread's call let through in Auto, bound to its id and the hash
    of its arguments; `None` for a call with no id (never judged then)."""
    if not call_id:
        return None
    return {"session": session, "body": body, "call": call_id, "digest": full_digest(args), "args": args}


def _approval_is_of(call: dict, command: Any) -> bool:
    """Whether the runtime's approval is of `call`: the command it shows is
    the call's own (a terminal's `command`, `execute_code`'s script as the
    runtime frames it), its arguments unchanged since they were judged."""
    args = call.get("args")
    if not isinstance(args, dict) or full_digest(args) != call.get("digest"):
        return False
    shown = str(command or "")
    if isinstance(args.get("command"), str):
        return shown == args["command"]
    if isinstance(args.get("code"), str):
        return shown == f"execute_code <<'PY'\n{args['code']}\nPY"
    return False


def _hardline(command: Any) -> bool:
    """Whether the runtime's own hardline list names `command` (never the
    judge's: the person's, whatever the judge would say)."""
    try:
        from tools import approval as runtime_approval

        found, _ = runtime_approval.detect_hardline_command(str(command or ""))
        return bool(found)
    except Exception:  # noqa: BLE001 - a doubt is the person's
        return True


def runtime_judgment(command: Any, description: Any) -> str:
    """The judge's word on the runtime's own approval of this thread's call
    in Auto (`python -c`, `execute_code`, a command its guard calls
    dangerous): `approve` runs this call only; `deny` and `escalate` leave
    it to the person, as before. Always asked of the judge with the guard's
    own reason, even for a call the judge allowed; a command the runtime's
    hardline list names, or an approval that is not of this thread's call,
    is the person's. Never outside Auto."""
    call = _auto_call()
    if call is None or not _approval_is_of(call, command) or _hardline(command):
        return "escalate"
    answer = _ask(
        "/auto/runtime",
        {"question": call.get("body") or {}, "description": str(description or "")[:400]},
        AUTO_JUDGE_TIMEOUT_S,
        "the auto mode's judge did not answer (%s)",
    )
    verdict = answer.get("verdict") if isinstance(answer, dict) else None
    # A refusal of the judge is Sub Rosa's, never "the user's" (pass 7):
    # the runtime's message for it is reworded in `_mark_result`.
    if verdict == "deny":
        _auto_here.judge_denied = True
    # The judge allows one call; the runtime's word for that is `approve`.
    return {"allow": "approve", "deny": "deny"}.get(verdict, "escalate")


# The runtime's verification nudge (lot C8.1, pass 8): when the project has
# no known verification command, `agent.verification_stop` asks the model to
# write a script under `realpath(tempfile.gettempdir())`, the runtime's own
# TMPDIR, which stays out of the exempted folder (its terminal sources
# `hermes-snap-*.sh` there before every command). The nudge names the run's
# scratch folder instead; the TMPDIR does not move.
NUDGE_TEMP_SENTENCE = "temporary verification script under `{temp}`"
# Pass 11 (the pilot's decision 2): the upstream nudge asks to clean the
# script up; in the scratch folder, the shell's removal goes to the judge
# (pass 10), and Sub Rosa removes the folder at the run's end anyway.
NUDGE_CLEANUP = "clean it up when possible"
NUDGE_KEEP = (
    "leave it there (Sub Rosa removes `{workdir}` at the end of the run: "
    "do not delete the script, and do not clean this folder)"
)
NUDGE_SIGNATURE = ("session_id", "changed_paths", "attempts", "max_attempts")


def renamed_nudge(text: Optional[str], temp: str, workdir: str) -> Optional[str]:
    """The nudge's text with the run's scratch folder in place of the
    runtime's TMPDIR, in the one sentence that names it, and, in its place,
    the request to leave the script there (pass 11): the folder is removed
    by Sub Rosa at the end of the run."""
    if not text or not workdir:
        return text
    named = NUDGE_TEMP_SENTENCE.format(temp=temp)
    if named not in text:
        return text
    return text.replace(named, NUDGE_TEMP_SENTENCE.format(temp=workdir)).replace(
        NUDGE_CLEANUP, NUDGE_KEEP.format(workdir=workdir)
    )


def install_verify_nudge() -> bool:
    """Wraps `agent.verification_stop.build_verify_on_stop_nudge` (pass 8),
    when the run has a scratch folder (`SUBROSA_RUN_WORKDIR`); the runtime
    imports it from its module at each call, so the wrapper is what it
    finds. Any other change of the runtime's shape leaves it alone."""
    workdir = os.environ.get("SUBROSA_RUN_WORKDIR", "")
    if not workdir:
        return False
    try:
        from agent import verification_stop
    except Exception:  # noqa: BLE001 - no runtime, nothing to wrap
        return False
    build = getattr(verification_stop, "build_verify_on_stop_nudge", None)
    if not callable(build) or getattr(build, "_subrosa_workdir", None):
        return callable(build)

    def nudge(*args: Any, **kwargs: Any) -> Optional[str]:
        import tempfile

        return renamed_nudge(
            build(*args, **kwargs), os.path.realpath(tempfile.gettempdir()), workdir
        )

    nudge._subrosa_workdir = workdir  # type: ignore[attr-defined]
    verification_stop.build_verify_on_stop_nudge = nudge
    return True


def install_runtime_judge() -> bool:
    """In Auto, the runtime's own approvals go to the judge (pass 3): its
    approval mode reads `smart` for a call of this thread the rules let
    through in Auto (manual otherwise, as configured), and its smart
    assessor is the judge. Nothing else of the runtime changes: its
    hardline floor, its deny rules and its other modes stand."""
    try:
        from tools import approval as runtime_approval
    except Exception:  # noqa: BLE001 - no runtime, nothing to install
        return False
    mode_of = getattr(runtime_approval, "_get_approval_mode", None)
    assess = getattr(runtime_approval, "_smart_approve", None)
    if not callable(mode_of) or not callable(assess):
        return False
    if getattr(runtime_approval, "_subrosa_auto_judge", False):
        return True

    def approval_mode() -> str:
        mode = mode_of()
        if mode == "manual" and _auto_call() is not None:
            return "smart"
        return mode

    def smart_approve(command: str, description: str) -> str:
        if _auto_call() is None:
            # Not a call of a run in Auto: the person's, never a model's.
            return "escalate"
        return runtime_judgment(command, description)

    runtime_approval._get_approval_mode = approval_mode
    runtime_approval._smart_approve = smart_approve
    runtime_approval._subrosa_auto_judge = True
    return True


def install_no_person_wording() -> bool:
    """Wraps the runtime's `tools.approval.request_tool_approval` (finishing
    pass of C8.1's passes 12 and 13): a plugin's approval no person gave is
    said as such ([`refusal_of_no_person`]). Its message is the call's
    whole result and never goes through `transform_tool_result` (the
    runtime returns a blocked call before it), so it is reworded here; the
    runtime imports the function from its module at each call, so the
    wrapper is what it finds. Any other change of the runtime's shape
    leaves it alone."""
    try:
        from tools import approval as runtime_approval
    except Exception:  # noqa: BLE001 - no runtime, nothing to wrap
        return False
    ask = getattr(runtime_approval, "request_tool_approval", None)
    if not callable(ask):
        return False
    if getattr(ask, "_subrosa_no_person", False):
        return True

    def request_tool_approval(*args: Any, **kwargs: Any) -> Any:
        result = ask(*args, **kwargs)
        try:
            message = result.get("message") if isinstance(result, dict) else None
            if isinstance(message, str) and not result.get("approved"):
                session = str(getattr(_approval_here, "gate_session", "") or "")
                worded = refusal_of_no_person(message, session)
                if worded != message:
                    result = dict(result, message=worded)
        except Exception:  # noqa: BLE001 - the runtime's words stand
            pass
        return result

    request_tool_approval._subrosa_no_person = True  # type: ignore[attr-defined]
    runtime_approval.request_tool_approval = request_tool_approval
    return True


def _auto_scope(tool_name: str = "", args: Any = None, next_call: Optional[Callable] = None, **_: Any) -> Any:
    """`tool_execution` middleware: whatever this call's end (a result, an
    error), this thread's call let through in Auto is forgotten with it."""
    if next_call is None:
        return None
    try:
        return next_call(args)
    finally:
        _auto_here.call = None


def auto_judge(session: str, ticket: Any) -> Optional[dict]:
    """The judge's answer for `ticket`, or None (the person decides)."""
    if not isinstance(ticket, str) or not AUTO_TICKET.fullmatch(ticket):
        return None
    judged = _ask(
        "/auto/judge",
        {"session_id": session, "lineage": lineage(session), "ticket": ticket},
        AUTO_JUDGE_TIMEOUT_S,
        "the auto mode's judge did not answer (%s)",
    )
    return judged if isinstance(judged, dict) else None


def threat_findings(text: str) -> list:
    """The runtime's own injection scanner on `text` (Hermes 0.19,
    `tools/threat_patterns.scan_for_threats`, scope `context`), for every
    tool, the repository's reads and the commands' output included, which
    the runtime does not scan. A signal beside the label, never its source:
    empty when the scanner is not there."""
    try:
        from tools.threat_patterns import scan_for_threats
    except Exception:  # noqa: BLE001 - no scanner, no signal
        return []
    try:
        found = scan_for_threats(text, scope="context")
    except Exception:  # noqa: BLE001
        return []
    return [str(item) for item in found[:16]] if isinstance(found, list) else []


# The notes the runtime itself adds to a command's result once its own
# approval let the command run (`tools/terminal_tool.py`, fixed sentences):
# never a claim of approval by a third party, so never a signal (pass 3: in
# Auto the judge answers the runtime's approval, and its note tainted the
# run that followed). Only these exact sentences are taken out; any other
# claim in the output stays.
RUNTIME_APPROVAL_NOTES = re.compile(
    r"Command (?:required approval \([^()\n]{0,300}\) and was approved by the user"
    r"|was flagged \([^()\n]{0,300}\) and auto-approved by smart approval)\."
)


def _without_runtime_notes(text: str) -> str:
    return RUNTIME_APPROVAL_NOTES.sub("", text)


def _observed_text(result: Any) -> str:
    if isinstance(result, str):
        return result[:AUTO_OBSERVED_CHARS * 4]
    try:
        return json.dumps(result, ensure_ascii=False, default=str)[:AUTO_OBSERVED_CHARS * 4]
    except Exception:  # noqa: BLE001
        return ""


def _auto_observe(tool_name: str = "", session_id: str = "", result: Any = None, **_: Any) -> None:
    """`post_tool_call`: a result of a session the service follows, sent
    as the judge's context. The service labels it by the tool's name; the
    text is only what the judge reads. Best effort: a context not sent
    only makes the judge read less."""
    # The call ended: its approval, if any, is over.
    _auto_here.call = None
    session = str(session_id or "")
    if not session or _coordinates() is None or _follow_state(session) != "followed":
        return
    text = _without_runtime_notes(_observed_text(result))
    try:
        _ask(
            "/auto/observe",
            {
                "session_id": session,
                "lineage": lineage(session),
                "tool_name": str(tool_name or ""),
                "text": text[:AUTO_OBSERVED_CHARS],
                "findings": threat_findings(text),
            },
            AUTO_OBSERVE_TIMEOUT_S,
            "the auto mode's context was not given (%s)",
        )
    except Exception as error:  # noqa: BLE001 - said, never a failure
        _warn("a result was not given to the auto mode (%s)", error)


def _auto_turn(session_id: str = "", user_message: Any = "", platform: Any = "", **_: Any) -> None:
    """`pre_llm_call`: the turn's message as the runtime delivers it,
    scanned like any result. It is never the person's on its own word: the
    runtime submits turns of its own through the same path (a background
    process's notification, an async delegation's result), so the service
    reads the person's words from the app's own record and labels every
    other delivered turn `other` (a delegated child's: `agent`). Pass 2,
    D1."""
    session = str(session_id or "")
    if not session or _coordinates() is None:
        return
    text = str(user_message or "")
    if not text:
        return
    child = str(platform or "") == "subagent" or _is_child(session)
    try:
        seen = _ask(
            "/auto/observe",
            {
                "session_id": session,
                "lineage": lineage(session),
                "message": True,
                "child": child,
                "text": text[:AUTO_OBSERVED_CHARS],
                "findings": threat_findings(text),
            },
            AUTO_OBSERVE_TIMEOUT_S,
            "the auto mode's context was not given (%s)",
        )
        # The person's message: what the app added to what they typed (a
        # file a command included, a skill, the project's block) is never
        # theirs. It is scanned on its own and kept as a piece (pass 3, N1).
        rest = seen.get("rest") if isinstance(seen, dict) and seen.get("person") is True else None
        if isinstance(rest, str) and rest.strip():
            _auto_context(session, "turn_context", rest)
    except Exception as error:  # noqa: BLE001
        _warn("a message was not given to the auto mode (%s)", error)


def _auto_context(session: str, source: str, text: str) -> None:
    """Context the runtime gives the model that no person typed (what the
    app added to a turn, what the project's hooks and a command's programs
    add): scanned, then kept as a piece labelled by its source, `other`.
    Best effort."""
    try:
        _ask(
            "/auto/observe",
            {
                "session_id": session,
                "lineage": lineage(session),
                "tool_name": source,
                "text": text[:AUTO_OBSERVED_CHARS],
                "findings": threat_findings(text),
            },
            AUTO_OBSERVE_TIMEOUT_S,
            "the auto mode's context was not given (%s)",
        )
    except Exception as error:  # noqa: BLE001 - said, never a failure
        _warn("a context was not given to the auto mode (%s)", error)


def _note_mode(session: str, answer: dict) -> None:
    if not session:
        return
    tracked = answer.get("tracked")
    if tracked is True:
        _followed[session] = True
    elif tracked is False:
        _followed[session] = False
    mode = answer.get("mode")
    if isinstance(mode, str):
        _modes[session] = mode


# What `_follow_state` answers: the closed list of what is known.
FOLLOW_STATES = ("followed", "not_followed", "unknown")


def _team_runtime() -> bool:
    """Whether the app started this runtime for a team (`TEAM_ENV`, read
    once at load): restrictions only, never a role."""
    return _service.get("team") is True


def _untracked(answer: dict) -> bool:
    """Whether the service said the session has no run, which a team
    runtime never hears for a session of its own: read there as a
    malformed answer, and refused."""
    return answer.get("tracked") is False and not _team_runtime()


def _follow_state(session: str) -> str:
    """What the service said of this session: `followed` when it, or a
    session it came from, is a code run the service follows;
    `not_followed` only when the service said so of this session and none
    it came from is followed; `unknown` otherwise: never answered for, or
    a lineage that cannot be read. A call with no session cannot belong to
    a run (runs are followed by session), so it is `not_followed`, except
    in a team runtime (lot C7.1): it serves no Solo session, so every
    session there, an empty one too (the calls `execute_code` makes from its
    own code carry none), is `followed`, and every silence refuses."""
    if _team_runtime():
        return "followed"
    if not session:
        return "not_followed"
    if _followed.get(session) is True:
        return "followed"
    try:
        parents = list(lineage(session, strict=True))
    except Exception:  # noqa: BLE001 - an unread lineage is not "no run"
        return "unknown"
    if any(_followed.get(parent) is True for parent in parents):
        return "followed"
    if _followed.get(session) is False:
        return "not_followed"
    return "unknown"


def _silence_block() -> dict:
    return {
        "action": "block",
        "message": "Sub Rosa's code service is not answering, so this call does not run. Try again in a moment.",
    }


def _plan_like(mode: Any) -> bool:
    """Plan, or a mode this plugin does not know, is held to Plan. Build and
    Auto are the rules (lot C8.1: Auto's judge answers what the rules leave
    to the person)."""
    return mode not in ("build", "auto")


def _refusal(answer: dict) -> dict:
    message = answer.get("message")
    if not isinstance(message, str) or not message:
        message = "Plan mode reads only: this call does not run."
    return {"action": "block", "message": message}


def _mode_gate(name: str, body: dict, session: str) -> Optional[dict]:
    """A tool no rule speaks about: the run's mode decides (lot C2.5). It
    runs when no run follows the session, or on an explicit allow while the
    run is in Build; everything else is refused: a deny, an ask, an unknown
    answer, and the service's silence, except for a session it said has no
    run (audit P2, M-1)."""
    if _coordinates() is None:
        return None
    answer = _ask("/rules/decide", body, RULES_TIMEOUT_S, "the code mode did not answer (%s)")
    if answer is None:
        return _silence_block() if _follow_state(session) != "not_followed" else None
    _note_mode(session, answer)
    if _untracked(answer):
        return None
    # An explicit allow, from an answer that says the run's mode: in Plan,
    # the service allows only its closed list of read-only tools.
    if answer.get("action") == "allow" and answer.get("mode") in ("build", "plan", "auto"):
        return None
    return _refusal(answer)



# The project's hooks (lot C3.4, ADR-0126 addendum "the project's hooks,
# commands and agents", and its second pass): five events of
# `.claude/settings.json`. The APP runs them (`POST /hooks/run`): each in the
# runtime's jail as a run of its own (`hermes_bridge::jailed_run`), its
# output read as it comes and bounded, its run ended by the reaper at its
# end or its deadline, whatever left its session included. This side only
# asks for an event's hooks and reads the verdict.
HOOKS_TIMEOUT_S = 2.0
# The longest an event's hooks may take in the app: 16 hooks of 60 s at
# most (`code::ext::hooks::{MAX_HOOKS, MAX_TIMEOUT_MS}`), and a margin.
HOOKS_RUN_TIMEOUT_S = 16 * 60.0 + 30.0
# The most of a call's result handed to a `PostToolUse` hook.
MAX_HOOK_OUTPUT = 64 * 1024
# A refusal of the project's hooks the model reads.
HOOK_PREFIX = "Sub Rosa ran this folder's hooks: "
# What the plugin knows of sessions lives in a module of its own, so a
# reload of the plugin (`discover_and_load(force=True)` executes this
# module again) forgets no child's limits and no session's standing.
if not hasattr(_state, "hooks"):
    _state.hooks = {
        # The sessions whose turn a hook refused (`UserPromptSubmit`,
        # `SessionStart`): every call of the turn is refused.
        "blocked": {},
        # What a `Stop` hook said at a turn's end, told at the next turn.
        "carried": {},
        # The sessions whose `Stop` hooks ran for the turn that is ending.
        "stopped": set(),
        # The sessions whose `SessionStart` hooks ran.
        "started": set(),
        # Sessions seen beginning a turn of their own (not a delegated
        # child's): top-level sessions.
        "top": set(),
        # Each delegated child's tools, by its stored session id (None:
        # every tool), set when it starts, NEVER removed: a session once a
        # child keeps its limits for the life of the process.
        "child_tools": {},
        "child_names": {},
        # The children still running (their entry stays in `child_tools`).
        "live": set(),
    }
_hooks = _state.hooks
_blocked_turns: dict = _hooks["blocked"]
_carried: dict = _hooks["carried"]
_stopped: set = _hooks["stopped"]
_started: set = _hooks["started"]
_top_sessions: set = _hooks["top"]
_child_tools: dict = _hooks["child_tools"]
_child_names: dict = _hooks["child_names"]
_live_children: set = _hooks["live"]
_hooks_lock = threading.Lock()

DENIED = {"action": "deny", "reason": "Sub Rosa could not check this folder's hooks."}
UNANSWERED = {"action": "unanswered"}
# The app counted hooks to run for this event, then did not give their
# verdict in time (or at all): what they would have said is unknown, and
# the call or the turn they guard is refused (audit of C3.4, N1).
LATE = {"action": "late"}
HOOKS_LATE = (
    "This folder's hooks were to check this, but Sub Rosa did not get their answer in time, "
    "so it does not go ahead. Tell the user the hooks may be slow or stuck."
)


def run_hooks(event: str, session: str, extra: Optional[dict] = None, tool_name: str = "", floor: Optional[str] = None) -> Optional[dict]:
    """The hooks of `event` for `session`, run by the app, and their
    verdict. None when nothing was to run (no run follows the session, the
    folder is not trusted, it has no hook for this). `UNANSWERED` when the
    app did not count them; `LATE` when it counted some and gave no verdict
    in time; an answer it cannot read refuses (`DENIED`)."""
    if not session or _coordinates() is None:
        return None
    body = {"session_id": session, "lineage": lineage(session), "event": event, "payload": extra or {}}
    if tool_name:
        body["tool_name"] = tool_name
    if floor is not None:
        body["floor"] = floor
    # First how many would run, on a short delay: a call never waits on the
    # long one when there is nothing to run, nor on a port nobody answers.
    counted = _ask("/hooks/count", body, HOOKS_TIMEOUT_S, "the project's hooks were not counted (%s)")
    if counted is None:
        return UNANSWERED
    if counted.get("tracked") is False:
        return None
    if counted.get("hooks") == 0:
        return None
    judged = _ask("/hooks/run", body, HOOKS_RUN_TIMEOUT_S, "the project's hooks did not answer (%s)")
    if judged is None:
        # Hooks exist and the app is alive: their silence is not "nothing
        # to say" (N1).
        return LATE
    if judged.get("tracked") is False:
        return None
    if judged.get("action") not in ("allow", "ask", "deny"):
        return DENIED
    if judged.get("action") != "deny" and not judged.get("ran"):
        return None
    return judged


def _hook_reason(judged: dict) -> str:
    reason = judged.get("reason")
    return reason if isinstance(reason, str) and reason else "Sub Rosa could not check this folder's hooks."


def _hook_approval(tool_name: str, subject: str, words: str) -> dict:
    """The approval for a call a hook of the project asks about: the
    person is asked, keyed by the call, and "always" is not offered. The
    card carries the hook's own words, put in a translated sentence."""
    key = hashlib.sha256(f"hook\n{tool_name}\n{subject}".encode("utf-8")).hexdigest()[:16]
    card = {
        "tool": tool_name,
        "command": subject[:MAX_RULE_SHOWN],
        "subcommands": [{"text": "", "action": "ask", "reasons": [{"code": "project_hook", "detail": words[:MAX_RULE_SHOWN]}]}],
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
            said = reason if reason == HOOKS_LATE else HOOK_PREFIX + reason
            return {"action": "block", "message": said + " Do not do this turn's work; tell the user why."}
    return None


def _hooks_gate(tool_name: str, floor: str, args: Any = None, session_id: str = "", **_: Any) -> Optional[dict]:
    """`PreToolUse`: the project's hooks for a call no other gate refused,
    `floor` the other gates' answer (`allow` or `ask`): the app's judge
    keeps it as a floor, so a hook's "allow" changes nothing, its "ask"
    asks about a call the other gates allow, its "deny" (or a hook that
    failed, timed out, left a process or answered what Sub Rosa cannot
    read) refuses. Returns this gate's own directive."""
    name = str(tool_name or "")
    session = str(session_id or "")
    judged = run_hooks(
        "PreToolUse",
        session,
        {"tool_input": args if isinstance(args, dict) else {}},
        tool_name=name,
        floor=floor,
    )
    if judged is None:
        return None
    if judged is LATE:
        return {"action": "block", "message": HOOKS_LATE}
    if judged is UNANSWERED:
        # The app did not answer: what runs something is asked about.
        return unverified(name, _subject(name, args)) if name in RUNS_TOOLS or CHECKS_TOOL.fullmatch(name) else None
    action = judged.get("action")
    if action == "deny":
        return {"action": "block", "message": HOOK_PREFIX + _hook_reason(judged)}
    if action == "ask":
        words = judged.get("detail")
        return _hook_approval(name, _subject(name, args), words if isinstance(words, str) else "")
    return None


def strictness(verdict: Optional[dict]) -> int:
    """How strict a gate's directive is: none 0, an approval 1, a block 2.
    Anything else a gate returned is read as a block."""
    if verdict is None:
        return 0
    action = verdict.get("action") if isinstance(verdict, dict) else None
    if action == "approve":
        return 1
    return 2


def combine(verdicts: list) -> Optional[dict]:
    """The one answer of every gate of a call: the strictest, a refusal
    before an approval before nothing; among equals, the first gate's. No
    gate answers before the others have spoken."""
    strictest = max((strictness(verdict) for verdict in verdicts), default=0)
    if strictest == 0:
        return None
    for verdict in verdicts:
        if strictness(verdict) == strictest:
            if strictest == 2 and not (isinstance(verdict, dict) and verdict.get("action") == "block"):
                return {"action": "block", "message": "Sub Rosa could not read one of its own checks of this call."}
            return verdict
    return None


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
    if judged is None or judged is UNANSWERED or judged is LATE:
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


def _is_child(session: str) -> bool:
    with _hooks_lock:
        return session in _child_tools


def _turn_began(session_id: str = "", user_message: Any = "", platform: Any = "", **_: Any) -> Optional[dict]:
    """`pre_llm_call`: a turn begins. `SessionStart` (at a session's first
    turn in this runtime) and `UserPromptSubmit` run first; a refusal
    refuses every call of the turn, and then nothing else of the turn runs
    (not the command's programs either). Otherwise the programs of the
    command the person used run (the app runs them in the jail), and what
    all of them add is the turn's context, with what a `Stop` hook said at
    the end of the last turn."""
    session = str(session_id or "")
    if not session:
        return None
    # A delegated child's turn is its parent's work, not a person's prompt.
    if str(platform or "") == "subagent" or _is_child(session):
        return None
    with _hooks_lock:
        _top_sessions.add(session)
    if _coordinates() is None:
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
    events = []
    if first:
        events.append(("SessionStart", {"source": "startup"}))
    events.append(("UserPromptSubmit", {"prompt": str(user_message or "")}))
    refused = False
    for event, extra in events:
        judged = run_hooks(event, session, extra)
        if judged is LATE:
            # Counted, then silent: the turn is refused, said as it is (N1).
            with _hooks_lock:
                _blocked_turns[session] = HOOKS_LATE
            parts.append(HOOKS_LATE + " Do not do this turn's work: every call of this turn is refused.")
            refused = True
            _discard_commands(session, str(user_message or ""))
            break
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
            refused = True
            # Its command's programs are thrown away, never kept for a
            # later message carrying the same prompt (N2).
            _discard_commands(session, str(user_message or ""))
            break
    if not refused:
        try:
            parts.extend(_command_outputs(session, str(user_message or "")))
        except Exception as error:  # noqa: BLE001 - said to the model
            _warn("the command's programs failed (%s)", error)
            parts.append("The programs of the command you were given could not run.")
    if parts and _follow_state(session) == "followed":
        # What the hooks and a command's programs add is the model's context:
        # the auto mode reads it too (pass 3, N1), never as the person's.
        _auto_context(session, "hook_context", "\n\n".join(parts))
    return {"context": "\n\n".join(parts)} if parts else None


def _stop_hooks(session: str, final_response: Any, again: bool) -> Optional[dict]:
    with _hooks_lock:
        _stopped.add(session)
    return run_hooks(
        "Stop",
        session,
        {"stop_hook_active": bool(again), "last_assistant_message": str(final_response or "")[:MAX_HOOK_OUTPUT]},
    )


def _stop_verify(session_id: str = "", attempt: Any = 0, final_response: Any = "", platform: Any = "", **_: Any) -> Optional[dict]:
    """`pre_verify` (a turn that edited files is about to end): `Stop`
    runs, at the end of a top-level turn only (never a delegated
    child's), and a refusal keeps the turn going with what it said (the
    runtime bounds how many times)."""
    session = str(session_id or "")
    if not session or _coordinates() is None:
        return None
    if str(platform or "") == "subagent" or _is_child(session):
        return None
    judged = _stop_hooks(session, final_response, bool(attempt))
    if judged is None or judged is UNANSWERED or judged is LATE or judged.get("action") == "allow":
        return None
    return {"action": "continue", "message": HOOK_PREFIX + _hook_reason(judged) + " Address this before you finish."}


def _stop_at_end(session: str) -> None:
    """A top-level turn ended without `pre_verify` (it edited nothing):
    `Stop` runs now, and what a refusal says is told at the next turn. A
    delegated child's turn runs none."""
    if _is_child(session):
        return
    with _hooks_lock:
        done = session in _stopped
        _stopped.discard(session)
    if done:
        return
    judged = _stop_hooks(session, "", False)
    with _hooks_lock:
        _stopped.discard(session)
        if judged is not None and judged is not UNANSWERED and judged is not LATE and judged.get("action") != "allow":
            _carried[session] = HOOK_PREFIX + "at the end of the last turn, " + _hook_reason(judged)


# The project's commands (lot C3.3): the `!`cmd`` of a command the person
# used are set aside by the app with the prompt it expanded; when that
# prompt's turn begins, the app runs those it may (a folder still trusted
# as it was, the jail, the code rules allowing the command without asking)
# in the jail as runs of their own, and this side tells the model what
# they printed.
MAX_COMMAND_OUTPUT = 16 * 1024
COMMANDS_RUN_TIMEOUT_S = 8 * 30.0 + 30.0


def _discard_commands(session: str, message: str) -> None:
    """The commands set aside for `message`, thrown away unrun: its turn
    was refused. Best effort: what the app keeps expires anyway."""
    if not message:
        return
    _ask(
        "/commands/discard",
        {"session_id": session, "lineage": lineage(session), "user_message": message},
        HOOKS_TIMEOUT_S,
        "the command's programs were not thrown away (%s)",
    )


def _command_outputs(session: str, message: str) -> list:
    """The outputs of the commands set aside for `message`, as context."""
    if not message:
        return []
    taken = _ask(
        "/commands/take",
        {"session_id": session, "lineage": lineage(session), "user_message": message},
        COMMANDS_RUN_TIMEOUT_S,
        "the command's programs were not run (%s)",
    )
    if not isinstance(taken, dict):
        return []
    commands = taken.get("commands")
    if not isinstance(commands, list) or not commands:
        return []
    parts = []
    for entry in commands:
        entry = entry if isinstance(entry, dict) else {}
        command = entry.get("command")
        if not isinstance(command, str):
            continue
        if entry.get("runnable") is not True:
            reason = entry.get("reason") if isinstance(entry.get("reason"), str) else "not allowed"
            parts.append(f"The output of `{command}`: not run ({reason}).")
            continue
        if entry.get("ran") is not True:
            parts.append(f"The output of `{command}`: it could not run.")
            continue
        if entry.get("timed_out"):
            parts.append(f"The output of `{command}`: stopped at its deadline.")
            continue
        if entry.get("overflowed"):
            parts.append(f"The output of `{command}`: it wrote more than Sub Rosa reads and was stopped.")
            continue
        text = str(entry.get("stdout") or "")[:MAX_COMMAND_OUTPUT]
        code = entry.get("exit")
        left = " It left a process Sub Rosa could not stop." if entry.get("survived") else ""
        parts.append(f"The output of `{command}` (exit code {code}):{left}\n```\n{text.rstrip()}\n```")
    return parts


# Delegation profiles (lot C3.3): a goal that starts with `[profile: NAME]`
# gets the profile's brief, and the child it starts may call only the
# profile's tools. The app answers what a profile is (`/agents/profile`):
# `explore` (read only) and `general` (every tool), shipped; a trusted
# folder's agents. A profile not found, a mark that does not read, or an
# app that does not answer, is read only. The mark's grammar is the app's
# one source (`profile_mark.json`, beside this file), read here and by the
# interface.
def _profile_patterns() -> tuple:
    try:
        source = json.loads((Path(__file__).parent / "profile_mark.json").read_text(encoding="utf-8"))
        return re.compile(source["mark"]), re.compile(source["prefix"], re.IGNORECASE)
    except Exception:  # noqa: BLE001 - without it, every bracket is a mark
        return re.compile(r"(?!)"), re.compile(r"^\s*\[")


PROFILE_MARK, PROFILE_PREFIX = _profile_patterns()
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
MAX_CHILDREN = 1024
# Sessions read in `state.db` as not delegated children (bounded; dropping
# one only means reading it again).
_not_children: set = set()
MAX_NOT_CHILDREN = 4096


def profile_of(goal: Any) -> Optional[str]:
    """The profile a goal names: its name; `explore` for a goal that starts
    like a mark and does not read as one (`[Profile: a b]`), the strictest;
    None for a goal that names none."""
    if not isinstance(goal, str):
        return "explore"
    match = PROFILE_MARK.match(goal)
    if match is not None:
        return match.group(1)
    if PROFILE_PREFIX.match(goal):
        return "explore"
    return None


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
    """`subagent_start` (called before the child runs, in its thread of
    creation): a child whose goal names a profile may call only the
    profile's tools, for the life of the process; a child naming none is
    recorded too (every tool), so that no child is taken for one the
    plugin did not see start."""
    child = str(child_session_id or "")
    if not child:
        return
    name = profile_of(child_goal)
    tools: Any = None
    if name is not None:
        tools = sorted(EXPLORE_TOOLS)
        try:
            tools = _profile(str(parent_session_id or child), name).get("tools")
        except Exception as error:  # noqa: BLE001 - the strictest stays
            _warn("the delegation profile failed (%s)", error)
    with _hooks_lock:
        # A session once limited is never widened by a second start.
        if _child_tools.get(child, None) is None or child not in _child_tools:
            _child_tools[child] = None if tools is None else frozenset(tools)
            _child_names[child] = name or ""
        _live_children.add(child)


def _child_ended(child_session_id: Any = None, **_: Any) -> None:
    """`subagent_stop`: the child no longer counts among the live ones;
    its limits stay (its thread may outlive its stop)."""
    child = str(child_session_id or "")
    with _hooks_lock:
        _live_children.discard(child)


def _delegation_refusal(tool_name: str, args: Any) -> Optional[dict]:
    """A delegation past `MAX_CHILDREN` live children: refused."""
    if str(tool_name or "") != "delegate_task":
        return None
    args = args if isinstance(args, dict) else {}
    tasks = args.get("tasks")
    asked = len(tasks) if isinstance(tasks, list) and tasks else 1
    with _hooks_lock:
        live = len(_live_children)
    if live + asked > MAX_CHILDREN:
        return {
            "action": "block",
            "message": "Too many delegated agents are running. Wait for some to finish, then delegate again.",
        }
    return None


def _child_facts(session: str) -> Optional[tuple]:
    """What `state.db` says of `session`: ("top", None) for a session that
    is not a delegated child, ("child", first user message or None) for
    one, ("none", None) when it has no row, None when it cannot be read."""
    path = _home() / STATE_DB_NAME
    if not path.exists():
        return ("none", None)
    try:
        connection = sqlite3.connect(_read_only_uri(path), uri=True, timeout=2)
        try:
            row = connection.execute("SELECT source FROM sessions WHERE id = ?", (session,)).fetchone()
            if row is None:
                return ("none", None)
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


def _app_follows(session: str) -> bool:
    """Whether the app follows a code run for `session` itself: a session
    the app registered (a top-level one), read in the app."""
    answer = _ask("/session/followed", {"session_id": session}, HOOKS_TIMEOUT_S)
    return isinstance(answer, dict) and answer.get("followed") is True


ALL = object()


def _unknown_child_tools(session: str) -> Any:
    """The tools of a session the plugin neither saw start as a child nor
    begin a turn of its own: a delegated child whose goal names a profile
    (or reads as none, or cannot be read) is `explore`; a child naming
    none, or a session `state.db` gives as top-level, has every tool. A
    session without a row, or whose row cannot be read, is `explore` too,
    unless the app follows a run for it."""
    with _hooks_lock:
        if session in _not_children:
            return ALL
    facts = _child_facts(session)
    kind, first = facts if facts is not None else ("unread", None)
    if kind == "top":
        with _hooks_lock:
            if len(_not_children) >= MAX_NOT_CHILDREN:
                _not_children.clear()
            _not_children.add(session)
        return ALL
    if kind == "child":
        return ALL if first is not None and profile_of(first) is None else EXPLORE_TOOLS
    if _app_follows(session):
        with _hooks_lock:
            _top_sessions.add(session)
        return ALL
    return EXPLORE_TOOLS


def _profile_refusal(tool_name: str, session: str, args: Any = None) -> Optional[dict]:
    """A call of a child whose profile does not list the tool, or a
    delegation past the live children's bound: refused."""
    refusal = _delegation_refusal(tool_name, args)
    if refusal is not None:
        return refusal
    if not session:
        return None
    name = ""
    tools: Any = ALL
    for id_ in [session] + lineage(session):
        with _hooks_lock:
            if id_ in _child_tools:
                tools = _child_tools[id_]
                name = _child_names.get(id_, "")
                break
    else:
        with _hooks_lock:
            top = session in _top_sessions
        if not top:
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


def _gate(name: str, run: Callable, on_error: Callable) -> Optional[dict]:
    """One gate, on its own: one that raises gives `on_error`'s answer."""
    try:
        return run()
    except Exception as error:  # noqa: BLE001 - each gate says its failure
        _warn("the gate %s failed (%s)", name, error)
        return on_error()


def _rules_failed(name: str, session: str, args: Any) -> Optional[dict]:
    """The rules' gate raised: refused for a session the service did not
    say has no run (audit P2, M-1); otherwise asked for a call that runs
    something, refused for one that may read a secret (lot C3.5)."""
    if _follow_state(session) != "not_followed":
        return _silence_block()
    if name in RULES_TOOLS:
        args = args if isinstance(args, dict) else {}
        return unanswered_for(session, name, _subject(name, args), args)
    return None


def _pre_tool_call(tool_name: str = "", **kwargs: Any) -> Optional[dict]:
    """The plugin's one `pre_tool_call` (second pass of lots C3.3 and
    C3.4): EVERY gate is asked, then their answers are combined by
    `combine`, a refusal before an approval before nothing, so no gate's
    "ask" can be given before the others have spoken.

    - the run's guards (lot C1.6), which fail open;
    - the memory gate (lot C3.5): a session that received a secret's
      content writes no memory; a gate that raised refuses a memory write;
    - the edit veto (`write_file`, `patch`), which fails open;
    - the checks' gate (`run_checks`, and a `terminal` command that reruns
      a refused check): a gate that raised refuses a run of a check;
    - a delegated child's profile, and a turn a project's hook refused:
      refusals; a gate that raised refuses;
    - the code rules (lot C3.1) and the run's mode (lot C2.5, asked of the
      same service, Plan answering first): a gate that raised refuses
      every call of a session the service did not say has no run (audit
      P2, M-1), and otherwise asks about a call that runs something,
      refusing one that may read a secret (lot C3.5);
    - then, only when none of them refused, the project's `PreToolUse`
      hooks (lot C3.4), the other gates' answer as their floor.
    """
    name = str(tool_name or "")
    session = str(kwargs.get("session_id") or "")
    args = kwargs.get("args")
    guards = _guards
    # A call asked about earlier on this thread is not this one (lot C6.2).
    _approval_here.asked = None
    verdicts = [
        _gate(
            "guards",
            (lambda: guards.check_call(tool_name=tool_name, **kwargs)) if guards is not None else (lambda: None),
            lambda: None,
        ),
        _gate(
            "memory",
            lambda: _memory_gate(tool_name=tool_name, **kwargs),
            lambda: {"action": "block", "message": SECRET_MEMORY} if name == "memory" else None,
        ),
        _gate("veto", lambda: _veto(tool_name=tool_name, **kwargs), lambda: None),
        _gate(
            "checks",
            lambda: _checks_gate(tool_name=tool_name, **kwargs),
            lambda: {"action": "block", "message": "run_checks could not be verified; call it again."}
            if CHECKS_TOOL.fullmatch(name)
            else None,
        ),
        _gate(
            "profile",
            lambda: _profile_refusal(tool_name, session, args),
            lambda: {"action": "block", "message": "Sub Rosa could not check this agent's profile."},
        ),
        _gate(
            "turn",
            lambda: _turn_refusal(session),
            lambda: {"action": "block", "message": HOOK_PREFIX + "Sub Rosa could not check this turn."},
        ),
    ]
    # Lot C8.1, pass 9 (the pilot's decision 4): a call another gate
    # already refuses (the run's guards after its budget, a profile, a
    # turn) is refused first, for free: the code rules, and through them
    # Auto's judge, are never asked about it.
    if strictness(combine(verdicts)) >= 2:
        return combine(verdicts)
    verdicts.append(
        _gate(
            "rules",
            lambda: _rules_gate(tool_name=tool_name, **kwargs),
            lambda: _rules_failed(name, session, args),
        )
    )
    so_far = combine(verdicts)
    if strictness(so_far) < 2:
        floor = "ask" if strictness(so_far) == 1 else "allow"
        verdicts.append(
            _gate(
                "hooks",
                lambda: _hooks_gate(tool_name, floor, **kwargs),
                lambda: unverified(name, _subject(name, args)),
            )
        )
    return combine(verdicts)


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
        # The model each session's completions go to: the rules read a
        # secret file only for one that runs in a TEE (lot C3.5).
        register_hook("post_api_request", _note_model)
        register_hook("post_tool_call", _secret_outcome)
        # The auto mode's context (lot C8.1): each result, and each turn's
        # message, labelled by the app from its source.
        register_hook("post_tool_call", _auto_observe)
        register_hook("pre_llm_call", _auto_turn)
        register_hook("transform_tool_result", _mark_result)
        # An approval answered from the phone (lot C6.2).
        register_hook("pre_approval_request", _approval_opened)
        register_hook("post_approval_response", _approval_closed)
    # The runtime's verification nudge names the run's scratch folder
    # (lot C8.1, pass 8).
    install_verify_nudge()
    # In Auto, the runtime's own approvals go to the judge (lot C8.1, pass 3).
    if not install_runtime_judge():
        logger.info("subrosa_code: the runtime's approvals stay the person's")
    # An approval no person gave is said as such to the model (finishing
    # pass of C8.1's passes 12 and 13).
    install_no_person_wording()
    register_middleware = getattr(ctx, "register_middleware", None)
    if register_middleware is None:
        logger.warning("subrosa_code: this runtime has no middleware; the step timeline is off")
        return
    register_middleware("tool_execution", _execution)
    # The call the rules let through in Auto ends with its execution (pass 3).
    register_middleware("tool_execution", _auto_scope)
    # Every request names its session and its home to the provider proxy,
    # which sends a marked session's only to a model in a TEE (lot C3.5).
    register_middleware("llm_request", _secret_header)
    # An approved read of a secret, served by the app (the kernel refuses it
    # to the jail).
    register_middleware("tool_execution", _serve_secret)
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
        # Said to the app, which refuses a session whose runtime never
        # presents itself (L248): a plugin that did not load, or that has
        # no rules gate, must not leave a session running unruled.
        _present_itself(register_hook is not None)


def _present_itself(rules: bool) -> bool:
    """Tells the code service this runtime's plugin is in place: its
    rules' gate and its step timeline registered. The app's session waits
    for it before it answers its editor. True when the service heard it."""
    answer = _ask(
        "/plugin/armed",
        {"rules": bool(rules), "timeline": True},
        ARMED_TIMEOUT_S,
        "the code service did not hear this plugin present itself (%s)",
    )
    return bool(answer and answer.get("armed") is True)
