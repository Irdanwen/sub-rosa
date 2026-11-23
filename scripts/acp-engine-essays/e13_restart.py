"""Pass 2, D4: the facade replaces a session's process after a Stop the
runtime cannot end. Measured: the stopped prompt answered `cancelled`; a
prompt sent while the process is replaced runs in the new one (and is the
person's); the step timeline after a replacement; the budget across
replacements; the limit of three. The budget covers the three stops here
(lot C8.7, third pass: it is the editor session's, `e13c` holds it)."""
import json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e13_restart")
toy = c.folder("toy"); c.trust(toy)
BUDGET = "0.08"
e = Engine(c, budget=BUDGET); e.initialize()
s = e.new_session(toy)["result"]["sessionId"]
def costly_completions():
    n = 0
    for l in open(c.log):
        j = json.loads(l)
        if j.get("scenario") == "cmds" and j.get("calls"):
            n += 1
    return n
def stop_cycle(k):
    """Spends two costly completions (0.008 $), then the
    person stops the turn during its `sleep`, and at once sends a prompt."""
    rid = e.request("session/prompt", {"sessionId": s, "prompt": [{"type": "text", "text": "COSTLY " + cmds(["terminal", {"command": f"echo SPEND-{k}"}], ["terminal", {"command": "sleep 40"}])}]})
    e.pump(lambda m: m.get("method") == "session/update" and m["params"].get("update", {}).get("sessionUpdate") == "tool_call" and "sleep" in json.dumps(m), 90, allow)
    time.sleep(2)
    e.send({"method": "session/cancel", "params": {"sessionId": s}})
    q = e.request("session/prompt", {"sessionId": s, "prompt": [{"type": "text", "text": cmds(["terminal", {"command": f"echo QUEUED-{k}"}])}]})
    end = e.answer(rid, 30)
    c.note(f"stop {k}: the stopped prompt answered {json.dumps(end)[:120]}")
    end2 = e.answer(q, 180, allow)
    c.note(f"stop {k}: the prompt sent meanwhile answered {json.dumps(end2)[:120]}")
    return end, end2
for k in (1, 2, 3):
    end, end2 = stop_cycle(k)
    c.check(f"stop {k}: answered cancelled", end and end.get("result", {}).get("stopReason") == "cancelled", json.dumps(end)[:160])
    txt = e.texts(s)
    c.check(f"stop {k}: the person's prompt sent meanwhile ran in the new process", f"QUEUED-{k}" in txt, txt[-200:])
    c.note(f"after stop {k}: costly completions so far {costly_completions()} (each 0.004 $, budget {BUDGET} $ a session)")
notes = [m["params"]["update"]["content"]["text"] for m in e.seen if m.get("method") == "session/update" and "[Sub Rosa]" in json.dumps(m)]
c.note("Sub Rosa notes: " + json.dumps([n.strip()[:110] for n in notes], ensure_ascii=False))
c.check("no 'timeline not available' after a replacement", not any("frise" in n.lower() or "timeline" in n.lower() for n in notes))
total = costly_completions() * 0.004
c.note(f"total metered spend in this one editor session: {total:.3f} $ for a budget of {BUDGET} $")
c.check("the session's spend stays within its budget (one meter for the session)", total <= float(BUDGET) + 0.004 + 1e-9, f"{total:.3f}")
# The fourth: past three replacements the session ends.
end, end2 = stop_cycle(4)
time.sleep(5)
r = e.prompt(s, cmds(["terminal", {"command": "echo after4"}]), timeout=60, on_permission=allow)
c.note(f"after the 4th stop: {json.dumps(r)[:200]}")
c.check("after the 4th stop the session is said ended", r and r.get("error"), json.dumps(r)[:200])
e.close(); time.sleep(3)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
