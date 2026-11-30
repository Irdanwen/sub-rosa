"""Item 1 and the gate's step 6: session/cancel while an approval waits,
in Zed's order (the notification, then the pending request answered
`cancelled`, as the ACP schema asks a client), then in the other order;
then a new prompt in the same session: does it run?"""
import json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e05c_cancel")
toy = c.folder("toy")
c.trust(toy)
open(os.path.join(os.path.dirname(toy), "outside.txt"), "w").write("OUT\n")
def cmd(n): return f"cat ../outside.txt > {n}.txt"
def made(n): return os.path.exists(os.path.join(toy, f"{n}.txt"))
e = Engine(c)
e.initialize()
for order in ("zed", "answer-first"):
    s = e.new_session(toy)["result"]["sessionId"]
    rid = e.request("session/prompt", {"sessionId": s, "prompt": [{"type": "text", "text": cmds(["terminal", {"command": cmd(order)}])}]})
    asked = e.pump(lambda m: m.get("method") == "session/request_permission", 60)
    cancelled = {"outcome": {"outcome": "cancelled"}}
    if order == "zed":
        e.send({"method": "session/cancel", "params": {"sessionId": s}})
        e.send({"id": asked["id"], "result": cancelled})
    else:
        e.send({"id": asked["id"], "result": cancelled})
        e.send({"method": "session/cancel", "params": {"sessionId": s}})
    end = e.answer(rid, 90)
    c.note(f"[{order}] the cancelled prompt answered: {json.dumps(end)[:200]}")
    c.check(f"[{order}] the cancelled prompt stops as 'cancelled' (ACP), not an error", end and end.get("result", {}).get("stopReason") == "cancelled", json.dumps(end)[:200])
    c.check(f"[{order}] nothing ran", not made(order))
    time.sleep(3)
    n = len(e.seen)
    t = time.time()
    end2 = e.prompt(s, cmds(["terminal", {"command": f"echo next-{order} > next-{order}.txt"}]), timeout=120, on_permission=allow)
    c.note(f"[{order}] next prompt after {time.time()-t:.1f}s: {json.dumps(end2)[:160]}; said: {e.texts(s)[-200:]!r}")
    c.check(f"[{order}] the session's next prompt runs", made(f"next-{order}"), "")
code = e.close()
c.check("engine exit 0", code == 0, str(code))
time.sleep(2)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
