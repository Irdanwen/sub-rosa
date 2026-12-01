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
- `stuckcancel`: a tool runs; on `session/cancel` it answers an error, and
  every later prompt is only "Queued for the next turn" (Hermes 0.19's
  broken stop, docs/hermes-code-surface.md, 8).
- `askstuck`: a permission asked; on the stop, the same broken end.
- `announce`: the runtime's slash commands, as Hermes announces them.
- `title`: a permission whose title and text hold invisible characters.
- `garbage`: a line that is not the protocol.
- `sleepforever`: a turn that never ends, a stop or not.
- `spend`: says it spent $0.42, as a session's process does, and a cent
  more once its input closes (its last word, while it is replaced).

FAKE_LINGER: seconds the process waits once its input closed, as a real
session stops its runtime.

Standard library only; started with `python3 -I`.
"""
import json
import os
import queue
import sys
import threading
import time
import uuid

OUT = sys.stdout
INBOX: "queue.Queue[dict]" = queue.Queue()
CHILD = "child-" + uuid.uuid4().hex[:12]
STATE = {"cwd": None, "next": 1, "stuck": False}
COMMANDS = ["help", "model", "tools", "context", "reset", "compact", "steer", "queue", "version"]


# What a `spend` turn said it spent; once its input closes, the process
# says a cent more, last (a completion after its last tick).
SPENT = [0.0]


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
            linger()
            sys.exit(0)
        if message.get("id") == rid and "method" not in message:
            return message
        handle(message)


def wait_cancel() -> None:
    while True:
        message = INBOX.get()
        if message.get("eof"):
            linger()
            sys.exit(0)
        if message.get("method") == "session/cancel":
            return
        handle(message)


def broken(rid) -> None:
    STATE["stuck"] = True
    send({"id": rid, "error": {"code": -32603, "message": "Internal error"}})


def prompt(rid, params: dict) -> None:
    text = " ".join(b.get("text", "") for b in params.get("prompt", []) if b.get("type") == "text").strip()
    session = params.get("sessionId")
    stop = "end_turn"
    if STATE["stuck"]:
        say("Queued for the next turn", session)
        send({"id": rid, "result": {"stopReason": "end_turn"}})
        return
    if text == "stuckcancel":
        update(session, {"sessionUpdate": "tool_call", "toolCallId": "t2", "title": "terminal: sleep 30", "kind": "execute", "status": "pending"})
        say("working", session)
        wait_cancel()
        return broken(rid)
    if text == "askstuck":
        answer = ask({"__method": "session/request_permission", "sessionId": session,
                      "toolCall": {"toolCallId": "t3", "title": "patch calc.py"},
                      "options": [{"optionId": "allow_once", "kind": "allow_once", "name": "Allow"},
                                  {"optionId": "deny", "kind": "reject_once", "name": "Deny"}]})
        say("asked answered:" + json.dumps((answer.get("result") or {}).get("outcome")), session)
        return broken(rid)
    if text == "spend":
        SPENT[0] = 0.42
        send({"method": "_subrosa/spent", "params": {"usd": 0.42}})
        say("spent", session)
        send({"id": rid, "result": {"stopReason": "end_turn"}})
        return
    if text == "sleepforever":
        say("sleeping forever", session)
        while not INBOX.get().get("eof"):
            pass
        linger()
        sys.exit(0)
    if text == "announce":
        update(session, {"sessionUpdate": "available_commands_update",
                         "availableCommands": [{"name": name, "description": name} for name in COMMANDS]})
    elif text == "title":
        answer = ask({"__method": "session/request_permission", "sessionId": session,
                      "toolCall": {"toolCallId": "t4", "title": "rm -rf ~\u202e\u2028gpj.exe\u001b[8m",
                                   "content": [{"type": "content", "content": {"type": "text", "text": "x\u2029y\U000e0041\u00ad"}}]},
                      "options": [{"optionId": "allow_once", "kind": "allow_once", "name": "Allow"},
                                  {"optionId": "deny", "kind": "reject_once", "name": "Deny"}]})
        say("title answered:" + json.dumps((answer.get("result") or {}).get("outcome")), session)
    elif text == "garbage":
        OUT.write("this is not a line of the protocol\n")
        OUT.flush()
    elif text == "fix":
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
    elif method == "session/new" and os.environ.get("FAKE_NOT_ARMED"):
        # What a session's process answers when its runtime's plugin never
        # presented itself (L248): the code alone, the sentence is the
        # facade's.
        send({"id": rid, "error": {"code": -32010, "message": "the text of a runtime"}})
    elif method == "session/new":
        STATE["cwd"] = params.get("cwd")
        send({"id": rid, "result": {"sessionId": CHILD, "modes": {"currentModeId": "default", "availableModes": [
            {"id": "default", "name": "Default"}, {"id": "accept_edits", "name": "Accept Edits"},
            {"id": "dont_ask", "name": "Don't Ask"}]}}})
    elif method == "session/prompt":
        prompt(rid, params)
    elif method == "session/cancel":
        pass
    elif rid is not None and method is not None:
        send({"id": rid, "error": {"code": -32601, "message": "no"}})


def linger() -> None:
    if SPENT[0]:
        send({"method": "_subrosa/spent", "params": {"usd": SPENT[0] + 0.01}})
    time.sleep(float(os.environ.get("FAKE_LINGER", "0")))


def load_plugin() -> None:
    """Loads the app's real code plugin the way Hermes does, when this
    process is the runtime of a session of the app (its coordinates came on
    an inherited descriptor) and the plugin sits beside this file. The
    plugin presents itself to the app's code service there, as the real one
    does; a session whose runtime has no plugin beside it plays a runtime
    whose plugin never loaded (L248)."""
    if not os.environ.get("SUBROSA_CODE_COORDS_FD"):
        return
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "subrosa_code.py")
    if not os.path.exists(path):
        return
    import importlib.util

    spec = importlib.util.spec_from_file_location("subrosa_code", path)
    module = importlib.util.module_from_spec(spec)
    sys.modules["subrosa_code"] = module
    spec.loader.exec_module(module)

    class Ctx:
        def register_hook(self, *_args, **_kwargs):
            pass

        def register_middleware(self, *_args, **_kwargs):
            pass

    module.register(Ctx())


def main() -> None:
    load_plugin()
    threading.Thread(target=reader, daemon=True).start()
    while True:
        message = INBOX.get()
        if message.get("eof"):
            linger()
            return
        handle(message)


main()
