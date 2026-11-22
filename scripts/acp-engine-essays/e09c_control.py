"""CONTROL of e09: editor 2 is NOT closed before the check. Item 1/6: two editors (two facades, one data folder, as two Zed windows),
one session each. Session 1's agent leaves a daemon (double fork, setsid:
an orphan of its jail, as `nohup server &` leaves). Does session 2's end
stop session 1's daemon while session 1 is still open? The daemon is the
bench's own (a `sleep` in python carrying a unique word); it is stopped by
its exact pid at the end if still there."""
import json, os, signal, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
WORD = "auditc87orphan" + str(os.getpid())
def daemon():
    ps = subprocess.run(["/bin/ps", "-axwwo", "pid=,ppid=,command="], capture_output=True, text=True).stdout
    return [(int(l.split(None, 2)[0]), int(l.split(None, 2)[1])) for l in ps.splitlines() if WORD in l and "bench" not in l and "/bin/ps" not in l and "e09_" not in l]
c = Case("e09c_control")
A = c.folder("toyA"); B = c.folder("toyB")
for d in (A, B): c.trust(d)
e1 = Engine(c); e1.initialize(); s1 = e1.new_session(A)["result"]["sessionId"]
e2 = Engine(c); e2.initialize(); s2 = e2.new_session(B)["result"]["sessionId"]
time.sleep(2)
code = f"import os,time; os.fork() and os._exit(0); os.setsid(); os.fork() and os._exit(0); time.sleep(300)"
e1.prompt(s1, cmds(["terminal", {"command": f"python3 -I -c '{code}' {WORD}; echo started"}]), timeout=120, on_permission=allow)
time.sleep(3)
d = daemon()
c.note(f"session 1's daemon: {d}")
c.check("session 1 left a daemon (orphan of its jail)", bool(d) and all(pp == 1 for _, pp in d), json.dumps(d))
code2 = "editor 2 left open (control)"
c.note(f"editor 2 closed: {code2}")
time.sleep(10)
d2 = daemon()
c.check("session 1's daemon survives the end of editor 2's session", bool(d2), json.dumps(d2))
r = e1.prompt(s1, cmds(["terminal", {"command": "echo s1-alive"}]), timeout=120, on_permission=allow)
c.check("session 1 still works", "s1-alive" in e1.texts(s1))
e2.close(); e1.close(); time.sleep(10)
d3 = daemon()
c.note(f"after editor 1 closed: {d3}")
for pid, _ in d3:
    cmd = subprocess.run(["/bin/ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
    if WORD in cmd:
        os.kill(pid, signal.SIGKILL); c.note(f"stopped the bench's own daemon {pid}")
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
