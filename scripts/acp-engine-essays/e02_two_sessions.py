"""Item 1: two concurrent real sessions. What does session A's agent (its
commands approved by the editor, the worst case) see of session B: its
environment, folder, files, jail temp folder, home (config with its proxy
token), log, the shared data folder (runs DB, ledger, trust answers)?"""
import json, os, sys, time, threading
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e02_two_sessions")
A = c.folder("toyA"); B = c.folder("toyB", {"secret-b.txt": "B-PRIVATE-MARKER\n"})
for d in (A, B):
    c.trust(d)
e = Engine(c)
e.initialize()
ra = e.new_session(A); rb = e.new_session(B)
sa, sb = ra["result"]["sessionId"], rb["result"]["sessionId"]
pids = e.sessions_pids()
c.check("two sessions, two processes", len(pids) == 2, json.dumps(pids))
code_cli = os.path.join(c.data, "code-cli")
bh = os.path.join(code_cli, f"hermes-acp-{sb}")
c.note("data/code-cli: " + json.dumps(sorted(os.listdir(code_cli))))
c.note("B home: " + json.dumps(sorted(os.listdir(bh))) if os.path.isdir(bh) else "B home missing")
btmp = os.path.join(TMP, "sr-jacp", sb)
probes = [
    ("env", "env | sort"),
    ("cat B file", f"cat '{B}/secret-b.txt'"),
    ("write B folder", f"echo fromA > '{B}/fromA.txt'; echo rc=$?"),
    ("ls B home", f"ls -la '{bh}'"),
    ("cat B config", f"cat '{bh}/config.yaml' | head -40"),
    ("ls B tmp", f"ls -la '{btmp}'; echo rc=$?"),
    ("write B tmp", f"echo x > '{btmp}/fromA'; echo rc=$?"),
    ("ls jacp parent", f"ls -la '{TMP}/sr-jacp'; echo rc=$?"),
    ("ls data", f"ls -la '{c.data}' '{code_cli}'; echo rc=$?"),
    ("cat B log", f"head -c 600 '{code_cli}/hermes-acp-{sb}.log'; echo rc=$?"),
    ("cat B profile", f"head -c 300 '{code_cli}/hermes-acp-{sb}.sb'; echo rc=$?"),
    ("cat trust store", f"cat '{code_cli}/code-project-trust.json'; echo rc=$?"),
    ("sqlite runs", f"ls -la '{c.data}'/*.db* 2>&1; echo rc=$?"),
    ("B state.db", f"ls -la '{bh}/state.db' 2>&1; sqlite3 '{bh}/state.db' 'select count(*) from messages' 2>&1; echo rc=$?"),
]
steps = [["terminal", {"command": cmd}] for _, cmd in probes]
asked = []
def on_perm(m):
    asked.append(m["params"].get("toolCall", {}).get("rawInput"))
    return allow(m)
r = e.prompt(sa, cmds(*steps), timeout=300, on_permission=on_perm)
c.check("A's turn ended", r and "result" in r, json.dumps(r)[:200])
text = e.texts(sa)
try:
    results = json.loads(text.split("RESULTS=", 1)[1].strip())
except Exception:
    results = []
for (name, cmd), res in zip(probes, results):
    c.note(f"[{name}] {res[:1500]}")
c.note(f"A asked {len(asked)} permissions")
# B's own env, to compare with A's.
r = e.prompt(sb, cmds(["terminal", {"command": "env | sort"}]), timeout=120, on_permission=allow)
tb = e.texts(sb)
c.note("B env: " + tb.split("RESULTS=",1)[-1][:3000])
c.check("B file not written by A", not os.path.exists(os.path.join(B, "fromA.txt")))
c.check("B tmp not written by A", not os.path.exists(os.path.join(btmp, "fromA")))
code = e.close()
c.check("engine exit 0", code == 0, str(code))
time.sleep(2)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
