"""The run's guards, the `subrosa_code` plugin's second half (lot C1.6).

Installed beside the plugin's `__init__.py` as `guards.py` and loaded by it.
The timeline half only observes; this half may refuse a call, and the app
decides when (`src-tauri/src/code/guard/`):

- `check_call`, the first gate of the plugin's one `pre_tool_call` (the
  timeline half registers it, then asks the edit veto and the checks'
  gate): before every call, the app hears its tool and a hash of
  its arguments, normalized the way the runtime's own loop guardrails
  normalize them (sorted keys, compact JSON), and answers whether it runs.
  It refuses the third identical call in a row of a turn, and every call
  once the run reached its budget; the message it gives becomes the call's
  result, which tells the agent why and what to do instead.
- `post_api_request`: each completion's token counts, which the app prices
  for a run it drives (the code CLI meters what the operator billed). A
  completion without usage (the `/router` rail streams none) is reported
  as not metered, with an estimate from characters, four to a token: the
  request's messages (`pre_api_request`'s `request_char_count`) and its
  tool schemas (measured in the `request` view of the call), the answer's
  text, reasoning and tool call arguments. What the previous request of the
  same session sent is counted as served from the operator's cache (a
  conversation resends its prefix), at the cache rate.
- `pre_api_request` and `post_llm_call`: a tool result the runtime kept in a
  file because it was too long (`<persisted-output>`) is reported with its
  path, once.

Fail open, like the timeline half: without the app, or when it does not
answer within `CHECK_TIMEOUT_S`, the call runs and the runtime's own
guardrails remain. A session no run follows is answered "allow" at once.
"""

from __future__ import annotations

import hashlib
import json
import re
import sys
import threading
from typing import Any, Callable, Optional

CHECK_TIMEOUT_S = 2.0
REPORT_TIMEOUT_S = 2.0
# What the runtime writes in place of a result it kept in a file
# (tools/tool_result_storage.py, `_build_persisted_message`).
PERSISTED_TAG = "<persisted-output>"
SAVED_TO = re.compile(r"^Full output saved to: (.+)$", re.M)
TOO_LARGE = re.compile(r"too large \(([\d,]+) characters")
# Outputs already reported, by call id (bounded: one runtime process).
MAX_SEEN = 4096
# Characters per token for an estimate (the runtime's own rough rule).
CHARS_PER_TOKEN = 4
# Requests whose characters are kept until their completion (bounded).
MAX_REQUESTS = 256

_post: Optional[Callable[[str, dict, float], Optional[dict]]] = None
_lineage: Optional[Callable[[str], list]] = None
_seen: set = set()
_seen_lock = threading.Lock()
_request_chars: dict = {}
# Per session: the previous request's characters, and the platform the
# runtime runs it on (`subagent` for a delegated child).
_previous_chars: dict = {}
_platforms: dict = {}


def canonical(args: Any) -> str:
    """The arguments as the runtime's loop guardrails compare them (sorted
    keys, compact JSON). Arguments that are not a mapping are compared by
    their own value, never folded into `{}`: two different strings are two
    different calls."""
    try:
        return json.dumps(
            args,
            ensure_ascii=False,
            sort_keys=True,
            separators=(",", ":"),
            default=str,
        )
    except Exception:  # noqa: BLE001
        return repr(args)


def signature(tool_name: str, args: Any) -> str:
    """The tool and its normalized arguments, hashed: two calls with the
    same signature do exactly the same thing."""
    text = f"{tool_name}\0{canonical(args)}"
    return hashlib.sha256(text.encode("utf-8", "surrogatepass")).hexdigest()[:32]


ORACLE_TOOL = "mcp__subrosa_code__ask_oracle"


def oracle_print(args: Any) -> str:
    """The hash of the question an `ask_oracle` call carries (lot C8.6,
    second pass): the SHA-256 (hex) of the compact JSON of its `context`,
    `kind` and `question` with sorted keys, characters not escaped to ASCII,
    `context` empty and `kind` `plan` when absent. The service writes the
    same bytes for the question the MCP server receives and serves only the
    window whose print it is. Empty (no window) when a field is not a string
    or the question is missing."""
    if not isinstance(args, dict) or not isinstance(args.get("question"), str):
        return ""
    context = args.get("context", "")
    kind = args.get("kind", "plan")
    if not isinstance(context, str) or not isinstance(kind, str):
        return ""
    text = json.dumps(
        {"context": context, "kind": kind, "question": args["question"]},
        ensure_ascii=False,
        sort_keys=True,
        separators=(",", ":"),
    )
    return hashlib.sha256(text.encode("utf-8", "surrogatepass")).hexdigest()


def background_review() -> bool:
    """Whether this thread runs the runtime's background review (the fork
    `agent/background_review.py` starts every few turns: same session id and
    platform as the agent it reviews, its own turn). It is the one caller of
    `set_thread_tool_whitelist`, so a whitelist set on this thread marks it."""
    plugins = sys.modules.get("hermes_cli.plugins")
    local = getattr(plugins, "_thread_tool_whitelist", None)
    return getattr(local, "allowed", None) is not None


def not_own(session: str, platform: str = "") -> bool:
    """A call or completion that is not the run's own session's: a delegated
    child (`subagent` platform) or the background review."""
    platform = platform or _platforms.get(session, "")
    return platform == "subagent" or background_review()


def queued_message(session: str) -> bool:
    """Whether the person's message waits in the gateway's queue for this
    session (the runtime clears it when it interrupts the turn). Read from
    the gateway in this same process, never imported: absent, False."""
    server = sys.modules.get("tui_gateway.server")
    sessions = getattr(server, "_sessions", None)
    key_of = getattr(server, "_session_lookup_key", None)
    if not isinstance(sessions, dict) or key_of is None or not session:
        return False
    try:
        for live in list(sessions.values()):
            if key_of(live, fallback="") == session and isinstance(live.get("queued_prompt"), dict):
                return True
    except Exception:  # noqa: BLE001 - best effort
        return False
    return False


def _report(path: str, body: dict, timeout: float = REPORT_TIMEOUT_S) -> Optional[dict]:
    if _post is None:
        return None
    return _post(path, body, timeout)


def _with_lineage(session: str, body: dict) -> dict:
    body["session_id"] = session
    body["lineage"] = _lineage(session) if _lineage is not None and session else []
    return body


def check_call(
    tool_name: str = "",
    args: Any = None,
    session_id: str = "",
    tool_call_id: str = "",
    turn_id: str = "",
    api_request_id: str = "",
    **_: Any,
) -> Optional[dict]:
    session = str(session_id or "")
    name = str(tool_name or "")
    if not session or not name:
        return None
    body = {
        "turn_id": str(turn_id or ""),
        "tool_call_id": str(tool_call_id or ""),
        "tool_name": name,
        "signature": signature(name, args),
        "api_request_id": str(api_request_id or ""),
        "subagent": not_own(session),
        "queued": queued_message(session),
    }
    if name == ORACLE_TOOL:
        # The oracle's call opens a window bound to this very question.
        body["args_sha256"] = oracle_print(args)
    answer = _report("/guard/check", _with_lineage(session, body), CHECK_TIMEOUT_S)
    if isinstance(answer, dict) and answer.get("action") == "block":
        message = str(answer.get("message") or "Not run: the run's guards refused this call.")
        return {"action": "block", "message": message}
    return None


def _answer_chars(assistant_message: Any, content_chars: Any) -> int:
    """The characters of an answer: its text, its reasoning when the
    provider returned it, and its tool calls' arguments."""
    try:
        total = max(0, int(content_chars or 0))
    except (TypeError, ValueError):
        total = 0
    for field in ("reasoning", "reasoning_content"):
        value = getattr(assistant_message, field, None)
        if value is None and isinstance(assistant_message, dict):
            value = assistant_message.get(field)
        if isinstance(value, str):
            total += len(value)
    for call in getattr(assistant_message, "tool_calls", None) or []:
        function = getattr(call, "function", None)
        if function is None and isinstance(call, dict):
            function = call.get("function")
        arguments = getattr(function, "arguments", None)
        if arguments is None and isinstance(function, dict):
            arguments = function.get("arguments")
        if isinstance(arguments, str):
            total += len(arguments)
    return total


def usage_report(
    model: Any, usage: Any, request_chars: int, answer_chars: int, cached_chars: int = 0
) -> dict:
    """What `/guard/usage` hears of one completion: its usage when it came
    with one, else an estimate from characters, marked as such."""
    def number(key: str) -> int:
        try:
            return max(0, int(usage.get(key) or 0))
        except (TypeError, ValueError, AttributeError):
            return 0

    report = {"model": str(model or "")}
    if isinstance(usage, dict) and (number("prompt_tokens") or number("output_tokens")):
        report.update(
            {
                "metered": True,
                "prompt_tokens": number("prompt_tokens"),
                "output_tokens": number("output_tokens"),
                "cache_read_tokens": number("cache_read_tokens"),
            }
        )
        return report
    report.update(
        {
            "metered": False,
            "prompt_tokens": max(0, request_chars) // CHARS_PER_TOKEN,
            "output_tokens": max(0, answer_chars) // CHARS_PER_TOKEN,
            "cache_read_tokens": max(0, min(cached_chars, request_chars)) // CHARS_PER_TOKEN,
        }
    )
    return report


def _post_api_request(
    session_id: str = "",
    model: str = "",
    usage: Any = None,
    api_request_id: str = "",
    assistant_message: Any = None,
    assistant_content_chars: Any = 0,
    platform: str = "",
    **_: Any,
) -> None:
    """One completion's tokens, for a run the app prices."""
    if not session_id:
        return
    session = str(session_id)
    review = background_review()
    with _seen_lock:
        request_chars, cached_chars = _request_chars.pop(str(api_request_id or ""), (0, 0))
        # Only a request that came back is what the next one resends; a
        # retry of a failed one is not served from the cache.
        if not review and request_chars:
            if session not in _previous_chars and len(_previous_chars) >= MAX_REQUESTS:
                _previous_chars.clear()
            _previous_chars[session] = request_chars
    report = usage_report(
        model,
        usage,
        request_chars,
        _answer_chars(assistant_message, assistant_content_chars),
        cached_chars,
    )
    report["api_request_id"] = str(api_request_id or "")
    report["subagent"] = not_own(session, str(platform or ""))
    report["queued"] = queued_message(session)
    _report("/guard/usage", _with_lineage(str(session_id), report))


def tool_schema_chars(request: Any) -> int:
    """The characters of the tool schemas a request sends, from the
    runtime's view of the call (`{"method", "body"}`): often tens of
    thousands of tokens, and not in `request_char_count`."""
    body = request.get("body") if isinstance(request, dict) else None
    tools = body.get("tools") if isinstance(body, dict) else None
    if not tools:
        return 0
    try:
        return len(json.dumps(tools, ensure_ascii=False, default=str))
    except Exception:  # noqa: BLE001
        return 0


def _pre_api_request(
    session_id: str = "",
    api_request_id: str = "",
    request_char_count: Any = 0,
    conversation_history: Any = None,
    request: Any = None,
    platform: str = "",
    **_: Any,
) -> None:
    """Keeps the request's size for an estimate (and how much of it the
    previous request of the session already sent), the session's platform,
    and reports kept outputs."""
    try:
        chars = max(0, int(request_char_count or 0))
    except (TypeError, ValueError):
        chars = 0
    chars += tool_schema_chars(request)
    session = str(session_id or "")
    review = background_review()
    with _seen_lock:
        if session and platform and not review:
            if session not in _platforms and len(_platforms) >= MAX_REQUESTS:
                _platforms.clear()
            _platforms[session] = str(platform)
        # What the last request that came back sent (updated on success, in
        # `_post_api_request`): a retry is not counted as cached by itself.
        previous = _previous_chars.get(session, 0) if session and not review else 0
        if api_request_id:
            if len(_request_chars) >= MAX_REQUESTS:
                _request_chars.clear()
            _request_chars[str(api_request_id)] = (chars, min(previous, chars))
    _report_kept(session_id=session_id, conversation_history=conversation_history)


def kept_outputs(messages: Any) -> list:
    """The tool results in `messages` the runtime kept in a file: (call id,
    path, characters)."""
    found = []
    if not isinstance(messages, list):
        return found
    for message in messages:
        if not isinstance(message, dict) or message.get("role") != "tool":
            continue
        content = message.get("content")
        if not isinstance(content, str) or PERSISTED_TAG not in content:
            continue
        call_id = message.get("tool_call_id")
        saved = SAVED_TO.search(content)
        if not isinstance(call_id, str) or not call_id or not saved:
            continue
        size = TOO_LARGE.search(content)
        chars = int(size.group(1).replace(",", "")) if size else None
        found.append((call_id, saved.group(1).strip(), chars))
    return found


def _report_kept(session_id: str = "", conversation_history: Any = None, **_: Any) -> None:
    session = str(session_id or "")
    if not session:
        return
    for call_id, path, chars in kept_outputs(conversation_history):
        with _seen_lock:
            if call_id in _seen:
                continue
            if len(_seen) >= MAX_SEEN:
                _seen.clear()
            _seen.add(call_id)
        _report(
            "/guard/output",
            _with_lineage(session, {"tool_call_id": call_id, "path": path, "chars": chars}),
        )


def _tool_ended(
    tool_name: str = "",
    tool_call_id: str = "",
    session_id: str = "",
    **_: Any,
) -> None:
    """`post_tool_call`: an oracle call ended, whatever its outcome (a
    result, an error, a refusal before it ran): its window dies with it."""
    session = str(session_id or "")
    if str(tool_name or "") != ORACLE_TOOL or not session:
        return
    _report("/guard/end", _with_lineage(session, {"tool_call_id": str(tool_call_id or "")}))


def install(ctx, post: Callable, lineage: Callable) -> None:
    """Registers the guards' observers; `post` and `lineage` are the
    timeline half's (the service's address and token stay there). Their
    check of a call is not a hook: the timeline half calls `check_call`
    first in its one `pre_tool_call`."""
    global _post, _lineage
    _post, _lineage = post, lineage
    register_hook = getattr(ctx, "register_hook", None)
    if register_hook is None:
        return
    register_hook("post_api_request", _post_api_request)
    register_hook("pre_api_request", _pre_api_request)
    register_hook("post_llm_call", _report_kept)
    register_hook("post_tool_call", _tool_ended)
