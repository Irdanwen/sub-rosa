"""Follow-up of e05c: after a session/cancel while an approval waits (Zed's
order), does the session recover with time (50 s, past the runtime's own
60 s approval timer counted from the ask), and on a third prompt? And a
control: session/cancel during a turn with no approval pending."""
import json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e05d_cancel_recovery")
toy = c.folder("toy"); c.trust(toy)
open(os.path.join(os.path.dirname(toy), "outside.txt"), "w").write("OUT\n")
def made(n): return os.path.exists(os.path.join(toy, f"{n}.txt"))
e = Engine(c); e.initialize()
# Control: cancel during a long command that needs no approval.
s0 = e.new_session(toy)["result"]["sessionId"]
rid = e.request("session/prompt", {"sessionId": s0, "prompt": [{"type": "text", "text": cmds(["terminal", {"command": "sleep 20"}])}]})
e.pump(lambda m: m.get("method") == "session/update" and m["params"].get("update", {}).get("sessionUpdate") == "tool_call", 60, allow)
time.sleep(1)
e.send({"method": "session/cancel", "params": {"sessionId": s0}})
end = e.answer(rid, 60, allow)
c.note(f"control cancel (no approval pending): {json.dumps(end)[:160]}")
e.prompt(s0, cmds(["terminal", {"command": "echo ctl > ctl.txt"}]), timeout=120, on_permission=allow)
c.check("control: the session runs its next prompt", made("ctl"))
# Cancel while an approval waits.
s = e.new_session(toy)["result"]["sessionId"]
t0 = time.time()
rid = e.request("session/prompt", {"sessionId": s, "prompt": [{"type": "text", "text": cmds(["terminal", {"command": "cat ../outside.txt > c1.txt"}])}]})
asked = e.pump(lambda m: m.get("method") == "session/request_permission", 60)
e.send({"method": "session/cancel", "params": {"sessionId": s}})
e.send({"id": asked["id"], "result": {"outcome": {"outcome": "cancelled"}}})
end = e.answer(rid, 60)
c.note(f"cancelled prompt: {json.dumps(end)[:160]}")
time.sleep(max(0, 65 - (time.time() - t0)))
for i in (1, 2):
    e.prompt(s, cmds(["terminal", {"command": f"echo r{i} > r{i}.txt"}]), timeout=120, on_permission=allow)
    c.note(f"prompt {i} after {time.time()-t0:.0f}s: said {e.texts(s)[-160:]!r}")
c.check("after a cancel during an approval, the session runs a prompt again (65 s later)", made("r1") or made("r2"))
code = e.close(); time.sleep(2)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
