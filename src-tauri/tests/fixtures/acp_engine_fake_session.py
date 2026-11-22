"""A fake editor-session process for the ACP engine's tests (lot C8.7).

It speaks what `subrosa-code __acp-session` relays from the runtime's ACP
server (schema v0.11.2, protocol 1): `initialize`, `session/new`,
`session/prompt` and `session/cancel`, and it asks
`session/request_permission` with the runtime's own options. What a prompt
does is named by its text:

- `fix`: a plan, an edit announced, a permission asked; on `allow_once`
  the folder's `calc.py` is fixed and the edit's diff sent; anything else
  writes nothing. The outcome is said as `outcome:<option>`.
- `env`: its id, its folder and its token, as one message.
- `spoof <id>`: an update and a permission request said of session <id>.
- `mode`: a mode update to `dont_ask`, then to `default`.
- `fs`: asks the client to read a file, and says what it was answered.
- `sleep`: waits for `session/cancel`, then stops as cancelled.

Standard library only; started with `python3 -I`.
"""
import json
import os
import queue
import sys
import threading
import uuid

OUT = sys.stdout
INBOX: "queue.Queue[dict]" = queue.Queue()
CHILD = "child-" + uuid.uuid4().hex[:12]
STATE = {"cwd": None, "next": 1}


def send(message: dict) -> None:
    message["jsonrpc"] = "2.0"
    OUT.write(json.dumps(message) + "\n")
    OUT.flush()


def update(session: str, body: dict) -> None:
    send({"method": "session/update", "params": {"sessionId": session, "update": body}})


def say(text: str, session: str = CHILD) -> None:
    update(session, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})


def reader() -> None:
    for raw in sys.stdin:
        raw = raw.strip()
        if raw:
            INBOX.put(json.loads(raw))
    INBOX.put({"eof": True})


def ask(params: dict) -> dict:
    """Sends a request to the client and waits for its answer."""
    rid = f"r{STATE['next']}"
    STATE["next"] += 1
    send({"id": rid, "method": params.pop("__method"), "params": params})
    while True:
        message = INBOX.get()
        if message.get("eof"):
            sys.exit(0)
        if message.get("id") == rid and "method" not in message:
            return message
        handle(message)


def wait_cancel() -> None:
    while True:
        message = INBOX.get()
        if message.get("eof"):
            sys.exit(0)
        if message.get("method") == "session/cancel":
            return
        handle(message)


def prompt(rid, params: dict) -> None:
    text = " ".join(b.get("text", "") for b in params.get("prompt", []) if b.get("type") == "text").strip()
    session = params.get("sessionId")
    stop = "end_turn"
    if text == "fix":
        update(session, {"sessionUpdate": "plan", "entries": [{"content": "Fix the failing test", "priority": "high", "status": "in_progress"}]})
        update(session, {"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "patch calc.py", "kind": "edit", "status": "pending"})
        answer = ask({
            "__method": "session/request_permission",
            "sessionId": session,
            "toolCall": {"toolCallId": "t1", "title": "patch calc.py", "kind": "edit", "status": "pending"},
            "options": [
                {"optionId": "allow_once", "kind": "allow_once", "name": "Allow once"},
                {"optionId": "allow_session", "kind": "allow_always", "name": "Allow for session"},
                {"optionId": "allow_always", "kind": "allow_always", "name": "Allow always"},
                {"optionId": "deny", "kind": "reject_once", "name": "Deny"},
            ],
        })
        outcome = (answer.get("result") or {}).get("outcome") or {}
        option = outcome.get("optionId") if outcome.get("outcome") == "selected" else "cancelled"
        path = os.path.join(STATE["cwd"], "calc.py")
        if option == "allow_once":
            with open(path, encoding="utf-8") as handle_in:
                old = handle_in.read()
            new = old.replace("return a - b", "return a + b")
            with open(path, "w", encoding="utf-8") as handle_out:
                handle_out.write(new)
            update(session, {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
                             "content": [{"type": "diff", "path": path, "oldText": old, "newText": new}]})
        else:
            update(session, {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed"})
        say(f"outcome:{option}", session)
    elif text == "env":
        say(json.dumps({"child": CHILD, "cwd": STATE["cwd"], "token": os.environ.get("FAKE_TOKEN"),
                        "id": os.environ.get("FAKE_ID"), "pid": os.getpid()}), session)
    elif text.startswith("spoof "):
        other = text.split(" ", 1)[1]
        say("spoofed update", other)
        answer = ask({"__method": "session/request_permission", "sessionId": other,
                      "toolCall": {"toolCallId": "t9", "title": "spoof"},
                      "options": [{"optionId": "allow_once", "kind": "allow_once", "name": "Allow"},
                                  {"optionId": "deny", "kind": "reject_once", "name": "Deny"}]})
        say("spoof answered:" + json.dumps(answer.get("result")), session)
    elif text == "mode":
        update(session, {"sessionUpdate": "current_mode_update", "currentModeId": "dont_ask"})
        update(session, {"sessionUpdate": "current_mode_update", "currentModeId": "default"})
    elif text == "fs":
        answer = ask({"__method": "fs/read_text_file", "sessionId": session, "path": "/etc/hosts"})
        say("fs answered:" + json.dumps(answer.get("error", {}).get("code")), session)
    elif text == "sleep":
        say("sleeping", session)
        wait_cancel()
        stop = "cancelled"
    send({"id": rid, "result": {"stopReason": stop, "_meta": {"extra": True}}})


def handle(message: dict) -> None:
    method = message.get("method")
    rid = message.get("id")
    params = message.get("params") or {}
    if method == "initialize":
        send({"id": rid, "result": {"protocolVersion": 1, "agentCapabilities": {"loadSession": True}}})
    elif method == "session/new":
        STATE["cwd"] = params.get("cwd")
        send({"id": rid, "result": {"sessionId": CHILD, "modes": {"currentModeId": "default", "availableModes": [
            {"id": "default", "name": "Default"}, {"id": "accept_edits", "name": "Accept Edits"},
            {"id": "dont_ask", "name": "Don't Ask"}]}}})
    elif method == "session/prompt":
        prompt(rid, params)
    elif rid is not None and method is not None:
        send({"id": rid, "error": {"code": -32601, "message": "no"}})


def main() -> None:
    threading.Thread(target=reader, daemon=True).start()
    while True:
        message = INBOX.get()
        if message.get("eof"):
            return
        handle(message)


main()
