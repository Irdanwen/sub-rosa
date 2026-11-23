"""Smoke: one real session on a trusted folder, one played command."""
import json, sys, time
import os; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e01_smoke")
toy = c.folder("toy")
c.check("trusted by subrosa-code trust", c.trust(toy)["state"] == "trusted")
e = Engine(c)
r = e.initialize()
c.check("initialize answered", r and "result" in r, json.dumps(r)[:300])
t0 = time.time()
r = e.new_session(toy)
c.check("session opened", r and "result" in r, json.dumps(r)[:600])
c.note(f"open took {time.time()-t0:.1f}s")
sid = r["result"]["sessionId"]
r = e.prompt(sid, cmds(["terminal", {"command": "echo hello; pwd; id -un"}]), on_permission=allow)
c.check("prompt ended", r and "result" in r, json.dumps(r)[:300])
c.note("texts: " + e.texts(sid)[-800:])
c.note("pids: " + json.dumps(e.sessions_pids()))
code = e.close()
c.check("engine exit 0", code == 0, str(code))
time.sleep(2)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
