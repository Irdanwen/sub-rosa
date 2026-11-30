"""Pass 2, B5: the facade's sweep of leftovers at its start. A leftover
nobody holds goes; one whose lock is held (here by this bench, a forged
lock) stays; a LIVE session of another facade on the same data folder is
left alone and goes on working."""
import fcntl, json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e14_leftovers")
cli = os.path.join(c.data, "code-cli"); os.makedirs(cli, exist_ok=True)
def leftover(i):
    h = os.path.join(cli, f"hermes-acp-{i}"); os.makedirs(h, exist_ok=True)
    open(os.path.join(h, "state.db"), "w").write("conversation")
    for suf in ("sb", "log", "hermes.pid"):
        open(os.path.join(cli, f"hermes-acp-{i}.{suf}"), "w").write("x")
    t = os.path.join(TMP, "sr-jacp", i); os.makedirs(t, exist_ok=True)
    return h
free = "a" * 32; held = "b" * 32
leftover(free); hh = leftover(held)
lockf = open(os.path.join(cli, f"hermes-acp-{held}.lock"), "w")
fcntl.flock(lockf, fcntl.LOCK_EX | fcntl.LOCK_NB)
toy = c.folder("toy"); c.trust(toy)
e1 = Engine(c); e1.initialize()
s1 = e1.new_session(toy)["result"]["sessionId"]
c.check("a leftover nobody holds is gone", not os.path.exists(os.path.join(cli, f"hermes-acp-{free}")) and not os.path.exists(os.path.join(cli, f"hermes-acp-{free}.log")) and not os.path.exists(os.path.join(TMP, "sr-jacp", free)))
c.check("a leftover whose lock is held stays (forged lock)", os.path.exists(hh))
# A second facade on the same data folder while e1's session lives.
e2 = Engine(c); e2.initialize()
time.sleep(2)
c.check("the live session's home survives another facade's start", os.path.isdir(os.path.join(cli, f"hermes-acp-{s1}")))
e1.prompt(s1, cmds(["terminal", {"command": "echo still-alive"}]), on_permission=allow)
c.check("the live session goes on", "still-alive" in e1.texts(s1))
e2.close(); e1.close(); time.sleep(2)
c.note("left in code-cli after both closed: " + json.dumps(sorted(f for f in os.listdir(cli) if f.startswith("hermes-acp-"))))
lockf.close()
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
