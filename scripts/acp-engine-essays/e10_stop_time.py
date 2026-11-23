"""How long a real session's process takes to stop once its input closed
(the time `ChildProcess::stop` blocks the facade's loop when the facade
ends a live session: a line out of the protocol, a handshake past its
time). Measured from the editor closing its side to the facade's exit,
one session, then two."""
import json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e10_stop_time")
A = c.folder("toyA"); B = c.folder("toyB")
for d in (A, B): c.trust(d)
for n in (1, 2):
    e = Engine(c); e.initialize()
    s = [e.new_session(A)["result"]["sessionId"]] + ([e.new_session(B)["result"]["sessionId"]] if n == 2 else [])
    e.prompt(s[0], cmds(["terminal", {"command": "echo warm"}]), on_permission=allow)
    t = time.time(); code = e.close(); took = time.time() - t
    c.note(f"{n} session(s): the facade exited {took:.1f}s after its input closed (exit {code})")
    c.check(f"{n} session(s): exit 0", code == 0)
time.sleep(2)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
