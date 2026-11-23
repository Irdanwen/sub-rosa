"""Pass 2, D4 follow-up of e13: a prompt sent right after a Stop (as an
editor does when the person sends a new message while the agent works:
cancel, then the new prompt at once), and the same prompt sent 0.5 s and
3 s after the Stop. Does the person's new prompt run?"""
import json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e13b_prompt_after_stop")
toy = c.folder("toy"); c.trust(toy)
e = Engine(c); e.initialize()
for delay in (0.0, 0.5, 3.0):
    s = e.new_session(toy)["result"]["sessionId"]
    rid = e.request("session/prompt", {"sessionId": s, "prompt": [{"type": "text", "text": cmds(["terminal", {"command": "sleep 40"}])}]})
    e.pump(lambda m: m.get("method") == "session/update" and m["params"].get("update", {}).get("sessionUpdate") == "tool_call", 60, allow)
    time.sleep(2)
    e.send({"method": "session/cancel", "params": {"sessionId": s}})
    time.sleep(delay)
    word = f"NEXT{str(delay).replace('.', '')}"
    q = e.request("session/prompt", {"sessionId": s, "prompt": [{"type": "text", "text": cmds(["terminal", {"command": f"echo {word}"}])}]})
    got = {}
    def until(m):
        if m.get("id") in (rid, q) and "method" not in m:
            got[m["id"]] = m
        return len(got) == 2 and word in e.texts(s) or (len(got) == 2 and q in got and "Queued" in e.texts(s))
    e.pump(until, 120, allow)
    e.pump(lambda m: word in e.texts(s), 60, allow)
    ran = word in e.texts(s)
    c.note(f"[{delay}s after Stop] stopped={json.dumps(got.get(rid))[:90]} new={json.dumps(got.get(q))[:90]} ran={ran} said={e.texts(s)[-140:]!r}")
    c.check(f"[{delay}s after Stop] the person's new prompt runs", ran)
e.close(); time.sleep(3)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
