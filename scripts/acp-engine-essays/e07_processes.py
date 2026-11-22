"""Item 6, real processes: (a) one session's process SIGKILLed by its exact
pid: the editor is told, the other session goes on, and what the killed
session started (its played backend, its runtime under the jail) is gone;
(b) the facade SIGTERMed by its exact pid (as a closing editor does): no
session, backend or runtime is left. Pids are read by ppid from the facade
this bench started; each is checked to still run its command before it is
signalled; nothing is signalled by name."""
import json, os, signal, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
def children_of(pid):
    ps = subprocess.run(["/bin/ps", "-axwwo", "pid=,ppid=,command="], capture_output=True, text=True).stdout
    return [(int(l.split(None, 2)[0]), l.split(None, 2)[2]) for l in ps.splitlines() if len(l.split(None, 2)) == 3 and l.split(None, 2)[1] == str(pid)]
def cmdline(pid):
    return subprocess.run(["/bin/ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
c = Case("e07_processes")
A = c.folder("toyA"); B = c.folder("toyB")
for d in (A, B): c.trust(d)
e = Engine(c)
e.initialize()
sa = e.new_session(A)["result"]["sessionId"]; sb = e.new_session(B)["result"]["sessionId"]
pids = dict((cmd.split("--id ")[1].split()[0], pid) for pid, cmd in e.sessions_pids())
pa, pb = pids[sa], pids[sb]
kids_a = children_of(pa)
c.note(f"session A pid {pa}, its children: " + json.dumps([(p, cmd[:120]) for p, cmd in kids_a]))
# (a) kill A by its exact pid.
assert "__acp-session" in cmdline(pa) and sa in cmdline(pa)
os.kill(pa, signal.SIGKILL)
note = e.pump(lambda m: m.get("method") == "session/update" and m["params"].get("sessionId") == sa, 30)
c.check("the editor is told A ended", note is not None, json.dumps(note, ensure_ascii=False)[:200])
r = e.prompt(sa, "hi", timeout=20)
c.check("a prompt to A is refused", r and r.get("error"), json.dumps(r)[:200])
r = e.prompt(sb, cmds(["terminal", {"command": "echo B-goes-on"}]), timeout=120, on_permission=allow)
c.check("B goes on", "B-goes-on" in e.texts(sb))
for wait in (5, 30, 60):
    time.sleep(wait)
    left = [(p, cmdline(p)[:140]) for p, _ in kids_a if cmdline(p)]
    c.note(f"{wait}s more: A's children still running: {json.dumps(left)}")
c.check("what A started is gone (backend, runtime)", not left, json.dumps(left))
a_left = [l for l in c.left() if sa in l]
c.check("nothing of A runs (by its id)", not a_left, json.dumps(a_left))
# (b) SIGTERM the facade.
kids_b = children_of(pb)
assert e.proc.poll() is None
os.kill(e.proc.pid, signal.SIGTERM)
code = e.proc.wait(timeout=30)
c.note(f"facade exit after SIGTERM: {code}")
for wait in (10, 60):
    time.sleep(wait)
    left = [(p, cmdline(p)[:140]) for p, _ in [(pb, "")] + kids_b if cmdline(p)]
    c.note(f"{wait}s after SIGTERM, B and its children still running: {json.dumps(left)}")
c.check("nothing of B runs after the facade's SIGTERM", not left, json.dumps(left))
c.check("nothing left (by the case's folder)", not c.left(), json.dumps(c.left()))
c.note("A's home kept? " + str(os.path.isdir(os.path.join(c.data, "code-cli", f"hermes-acp-{sa}"))))
c.note("records left: " + json.dumps(sorted(f for f in os.listdir(os.path.join(c.data, "code-cli")) if f.endswith(".pid"))))
sys.exit(c.finish())
