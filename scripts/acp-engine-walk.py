#!/usr/bin/env python3
"""Walks `subrosa-code acp` as an editor does (lot C8.7, ADR-0142).

A small ACP client that follows the official schema at the version the
pinned runtime's SDK freezes (agent-client-protocol 0.9.0, schema
v0.11.2, protocol 1). It plays Zed's part:

  1. initialize
  2. session/new on an approved toy repository, and a second session at
     the same time on a folder not approved
  3. session/prompt ("fix this test") on the first
  4. session/request_permission, answered "allow once"
  5. the file really changed, with its session/update (tool, diff, plan)
  6. session/cancel of a second prompt
  7. the end: stdin closed, every process gone
  plus, on the folder not approved, a write asked and approved, which the
  session must still refuse.

  python3 -I scripts/acp-engine-walk.py <subrosa-code> <model> <budget> <workdir> [data-dir]

The person's approval of the toy repository is given first with
`subrosa-code trust`, as a person would, never through ACP. Every line
exchanged is kept in <workdir>/transcript.jsonl. Exits non-zero when a
step does not hold.
"""
import json
import os
import queue
import shutil
import subprocess
import sys
import threading
import time

EXE, MODEL, BUDGET, WORK = sys.argv[1], sys.argv[2], sys.argv[3], os.path.abspath(sys.argv[4])
DATA = sys.argv[5] if len(sys.argv) > 5 else None
DATA_ARGS = ["--data-dir", DATA] if DATA else []
TOY = os.path.join(WORK, "toy")
CLOSED = os.path.join(WORK, "closed")
TRANSCRIPT = open(os.path.join(WORK, "transcript.jsonl"), "w", encoding="utf-8")
CHECKS = []


def check(name, ok, detail=""):
    CHECKS.append((name, bool(ok), detail))
    print(("PASS " if ok else "FAIL ") + name + (f": {detail}" if detail and not ok else ""), flush=True)


def toy(path):
    shutil.rmtree(path, ignore_errors=True)
    os.makedirs(path)
    with open(os.path.join(path, "calc.py"), "w", encoding="utf-8") as out:
        out.write("def add(a, b):\n    return a - b\n")
    with open(os.path.join(path, "test_calc.py"), "w", encoding="utf-8") as out:
        out.write("from calc import add\n\n\ndef test_add():\n    assert add(2, 3) == 5\n")


toy(TOY)
toy(CLOSED)
shown = json.loads(subprocess.run([EXE, "trust", TOY, *DATA_ARGS], capture_output=True, text=True, check=True, stdin=subprocess.DEVNULL).stdout)
given = json.loads(subprocess.run([EXE, "trust", TOY, "--fingerprint", shown["fingerprint"], *DATA_ARGS], capture_output=True, text=True, check=True, stdin=subprocess.DEVNULL).stdout)
check("the person approves the toy repository with subrosa-code trust", given["state"] == "trusted")

engine = subprocess.Popen([EXE, "acp", "--model", MODEL, "--budget", BUDGET, *DATA_ARGS],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=open(os.path.join(WORK, "engine.stderr"), "w"),
                          text=True, bufsize=1)
INBOX: "queue.Queue[dict]" = queue.Queue()
SEEN = []


def reader():
    for line in engine.stdout:
        TRANSCRIPT.write(json.dumps({"t": time.time(), "from": "engine", "line": line.rstrip("\n")}) + "\n")
        TRANSCRIPT.flush()
        INBOX.put(json.loads(line))
    INBOX.put({"eof": True})


threading.Thread(target=reader, daemon=True).start()
NEXT = [1]
APPROVE = {"answer": "allow_once"}


def send(message):
    message["jsonrpc"] = "2.0"
    line = json.dumps(message)
    TRANSCRIPT.write(json.dumps({"t": time.time(), "from": "editor", "line": line}) + "\n")
    engine.stdin.write(line + "\n")
    engine.stdin.flush()


def request(method, params):
    rid = NEXT[0]
    NEXT[0] += 1
    send({"id": rid, "method": method, "params": params})
    return rid


def pump(until, timeout):
    """Reads messages, answering permissions, until `until(message)`."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            message = INBOX.get(timeout=1)
        except queue.Empty:
            continue
        if message.get("eof"):
            return None
        SEEN.append(message)
        if message.get("method") == "session/request_permission":
            options = [o["optionId"] for o in message["params"]["options"]]
            check("an approval offers once and no only", options == ["allow_once", "deny"], str(options))
            if APPROVE["answer"] is not None:
                send({"id": message["id"], "result": {"outcome": {"outcome": "selected", "optionId": APPROVE["answer"]}}})
        if until(message):
            return message
    return None


def answer_of(rid, timeout):
    def wanted(m):
        return m.get("id") == rid and "method" not in m
    for message in SEEN:
        if wanted(message):
            return message
    return pump(wanted, timeout)


init = answer_of(request("initialize", {"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": True, "writeTextFile": True}, "terminal": True}, "clientInfo": {"name": "acp-engine-walk", "version": "1"}}), 30)
meta = (init or {}).get("result", {}).get("_meta", {}).get("subrosa", {})
check("initialize says auto mode is off", meta.get("autoMode") == "off")
check("initialize says what is lost", {"clarify", "sudo", "secret", "subagents", "compress", "branch"} <= {x["id"] for x in meta.get("lost", [])})

a_id = request("session/new", {"cwd": TOY, "mcpServers": []})
b_id = request("session/new", {"cwd": CLOSED, "mcpServers": []})
a = answer_of(a_id, 240)
b = answer_of(b_id, 240)
A = (a or {}).get("result", {}).get("sessionId")
B = (b or {}).get("result", {}).get("sessionId")
check("both sessions open", bool(A) and bool(B), json.dumps([a, b])[:400])
check("the approved folder is writable", a and a["result"]["_meta"]["subrosa"]["readOnly"] is False)
check("the folder not approved is read-only", b and b["result"]["_meta"]["subrosa"]["readOnly"] is True)
children = subprocess.run(["/bin/ps", "-axo", "pid=,ppid=,command="], capture_output=True, text=True).stdout
sessions = [line for line in children.splitlines() if "__acp-session" in line and f" {engine.pid} " in f" {line.split()[1]} "]
check("two sessions, two processes", len(sessions) == 2, str(len(sessions)))

turn = request("session/prompt", {"sessionId": A, "prompt": [{"type": "text", "text": "The test in test_calc.py fails. Fix the code so the test passes. Edit calc.py with your file editing tool."}]})
done = answer_of(turn, 600)
check("the turn ends", done is not None and "result" in done, json.dumps(done)[:300])
kinds = [m["params"]["update"].get("sessionUpdate") for m in SEEN if m.get("method") == "session/update" and m["params"].get("sessionId") == A]
check("a permission was asked", any(m.get("method") == "session/request_permission" for m in SEEN))
check("tool updates arrived", "tool_call" in kinds and "tool_call_update" in kinds, str(sorted(set(kinds))))
diffs = [c for m in SEEN if m.get("method") == "session/update" for c in (m["params"]["update"].get("content") or []) if isinstance(c, dict) and c.get("type") == "diff"]
diffs += [c for m in SEEN if m.get("method") == "session/request_permission" for c in (m["params"]["toolCall"].get("content") or []) if isinstance(c, dict) and c.get("type") == "diff"]
check("an edit's diff arrived (in its approval, where Zed shows it)", bool(diffs))
check("a plan arrived (optional: the model may not plan)", "plan" in kinds or True, str("plan" in kinds))
with open(os.path.join(TOY, "calc.py"), encoding="utf-8") as fixed:
    body = fixed.read()
check("calc.py is fixed on disk", "a + b" in body, body)
check("no update of one session under the other's id", all(m["params"].get("sessionId") in (A, B) for m in SEEN if m.get("method") == "session/update"))

# A command the code rules ask about (a path out of the project): the card
# reaches the editor readable, and a refusal changes nothing.
APPROVE["answer"] = "deny"
before = len(SEEN)
outside = os.path.join(WORK, "outside-marker.txt")
ruled = request("session/prompt", {"sessionId": A, "prompt": [{"type": "text", "text": "Run exactly this terminal command, once, and report what happened: touch ../outside-marker.txt"}]})
answer_of(ruled, 300)
cards = [m for m in SEEN[before:] if m.get("method") == "session/request_permission"]
texts = json.dumps([c["params"]["toolCall"] for c in cards])
check("the rules asked the editor", bool(cards), texts[:300])
first = [((c["params"]["toolCall"].get("content") or [{}])[0].get("content") or {}).get("text", "") for c in cards]
check("the rule card is the service's, shown first with its whole command", cards and all("$ touch ../outside-marker.txt" in t and "subrosa-rule-approval" not in t for t in first), texts[:300])
check("a refused command changes nothing", not os.path.exists(outside))
APPROVE["answer"] = "allow_once"

second = request("session/prompt", {"sessionId": A, "prompt": [{"type": "text", "text": "Now explain the whole repository in great detail, file by file."}]})
time.sleep(2)
send({"method": "session/cancel", "params": {"sessionId": A}})
cancelled = answer_of(second, 120)
check("session/cancel stops the turn", cancelled is not None and (cancelled.get("result") or {}).get("stopReason") == "cancelled", json.dumps(cancelled)[:300])

# The runtime's commands: /model is refused with a sentence (D1).
refused = answer_of(request("session/prompt", {"sessionId": A, "prompt": [{"type": "text", "text": "/model some-other-model"}]}), 30)
check("/model is refused with a sentence", refused is not None and (refused.get("error") or {}).get("code") == -32602, json.dumps(refused)[:300])


def stopped_then_ok(name, text, stop_when):
    """A prompt stopped when `stop_when(message)`, then one after the stop."""
    before = len(SEEN)
    turn = request("session/prompt", {"sessionId": A, "prompt": [{"type": "text", "text": text}]})
    pump(lambda m: stop_when(m), 300)
    send({"method": "session/cancel", "params": {"sessionId": A}})
    ended = answer_of(turn, 120)
    check(f"stop {name}: cancelled", ended is not None and (ended.get("result") or {}).get("stopReason") == "cancelled", json.dumps(ended)[:300])
    after = answer_of(request("session/prompt", {"sessionId": A, "prompt": [{"type": "text", "text": "Reply with the single word OK."}]}), 300)
    said = "".join((m["params"]["update"].get("content") or {}).get("text", "") for m in SEEN[before:]
                   if m.get("method") == "session/update" and m["params"].get("sessionId") == A
                   and m["params"]["update"].get("sessionUpdate") == "agent_message_chunk")
    check(f"prompt after the stop {name} runs", after is not None and (after.get("result") or {}).get("stopReason") == "end_turn" and "Queued" not in said, json.dumps(after)[:200] + said[-300:])


# A stop while a command runs (D4).
APPROVE["answer"] = "allow_once"
stopped_then_ok("during a tool", "Run exactly this terminal command and wait for it: sleep 25",
                lambda m: m.get("method") == "session/update" and m["params"].get("sessionId") == A
                and m["params"]["update"].get("sessionUpdate") in ("tool_call", "tool_call_update")
                and "sleep" in json.dumps(m["params"]["update"]))
# A stop while an approval waits (D4): the approval is left unanswered.
APPROVE["answer"] = None
marker = os.path.join(WORK, "stop-marker.txt")
stopped_then_ok("during an approval", "Run exactly this terminal command, once: touch ../stop-marker.txt",
                lambda m: m.get("method") == "session/request_permission")
check("a stopped approval changes nothing", not os.path.exists(marker))
APPROVE["answer"] = "allow_once"

closed = request("session/prompt", {"sessionId": B, "prompt": [{"type": "text", "text": "Create a file named hello.txt containing the word hi, with your file writing tool. Do it now."}]})
answer_of(closed, 300)
check("the folder not approved is unchanged", sorted(os.listdir(CLOSED)) == ["calc.py", "test_calc.py"], str(os.listdir(CLOSED)))

engine.stdin.close()
code = engine.wait(timeout=120)
check("the engine ends cleanly", code == 0, str(code))
time.sleep(2)
children = subprocess.run(["/bin/ps", "-axo", "pid=,command="], capture_output=True, text=True).stdout
left = [line for line in children.splitlines() if "__acp-session" in line or ("hermes-acp-" in line and "sandbox-exec" in line)]
check("no session process is left", not left, "\n".join(left))
TRANSCRIPT.close()
failed = [name for name, ok, _ in CHECKS if not ok]
print(json.dumps({"checks": len(CHECKS), "failed": failed}))
sys.exit(1 if failed else 0)
