"""Lot C8.7, third pass, N3: the budget is the editor session's, every
process it gets. A session of 0.01 $ spends two costly completions
(0.008 $), is stopped during its `sleep` (its runtime replaced), then asks
for two more: the new process starts with what the first spent, so the
session never spends more than its budget and one completion in flight,
and says it reached its budget."""
import json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e13c_session_budget")
toy = c.folder("toy"); c.trust(toy)
BUDGET = "0.01"
e = Engine(c, budget=BUDGET); e.initialize()
s = e.new_session(toy)["result"]["sessionId"]
def costly_completions():
    n = 0
    for l in open(c.log):
        j = json.loads(l)
        if j.get("scenario") == "cmds" and j.get("calls"):
            n += 1
    return n
def costly(k):
    return {"sessionId": s, "prompt": [{"type": "text", "text": "COSTLY " + cmds(["terminal", {"command": f"echo SPEND-{k}"}], ["terminal", {"command": "sleep 40"}])}]}
rid = e.request("session/prompt", costly(1))
e.pump(lambda m: m.get("method") == "session/update" and m["params"].get("update", {}).get("sessionUpdate") == "tool_call" and "sleep" in json.dumps(m), 90, allow)
time.sleep(2)
e.send({"method": "session/cancel", "params": {"sessionId": s}})
end = e.answer(rid, 30)
c.check("the stopped prompt answered cancelled", end and end.get("result", {}).get("stopReason") == "cancelled", json.dumps(end)[:160])
e.pump(lambda m: "[Sub Rosa]" in json.dumps(m) and "nouveau" in json.dumps(m, ensure_ascii=False) or "new one" in json.dumps(m), 120)
c.note(f"after the stop: costly completions {costly_completions()}")
for k in (2, 3):
    r = e.prompt(s, costly(k)["prompt"][0]["text"], timeout=120, on_permission=allow)
    c.note(f"costly prompt {k}: {json.dumps(r)[:200]}")
total = costly_completions() * 0.004
c.note(f"total metered spend in this one editor session: {total:.3f} $ for a budget of {BUDGET} $")
c.check("the session's spend stays within its budget and one completion", total <= float(BUDGET) + 0.004 + 1e-9, f"{total:.3f}")
said = json.dumps([m for m in e.seen], ensure_ascii=False)
c.check("the session says it reached its budget", "budget" in said, "")
e.close(); time.sleep(3)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
