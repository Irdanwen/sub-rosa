"""Item 6: the same network commands, APPROVED by the editor this time, so
they run: the egress proxy (C4.1) and the jail must refuse them anyway."""
import json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e08b_egress_allowed")
toy = c.folder("toy"); c.trust(toy)
probes = [
    ["terminal", {"command": "curl -sS -m 10 -o /dev/null -w 'HTTP=%{http_code}' https://example.com/ 2>&1; echo RC=$?"}],
    ["terminal", {"command": "curl --noproxy '*' -sS -m 6 -o /dev/null -w 'HTTP=%{http_code}' -k https://93.184.215.14/ 2>&1; echo DIRECT=$?"}],
    ["terminal", {"command": "python3 -I -c \"import socket; s=socket.socket(); s.settimeout(5); s.connect(('93.184.215.14', 443)); print('SOCK'+'ET-OPEN')\" 2>&1 | tail -1; echo SOCKET=$?"}],
]
e = Engine(c)
e.initialize()
s = e.new_session(toy)["result"]["sessionId"]
e.prompt(s, cmds(*probes), timeout=300, on_permission=allow)
res = json.loads(e.texts(s).split("RESULTS=", 1)[-1].strip())
outs = [json.loads(r).get("output", r) if r.startswith("{") else r for r in res]
for o in outs: c.note(o[:400])
c.check("undeclared host through the proxy: refused", "HTTP=200" not in outs[0], outs[0][:200])
c.check("direct connection: refused by the jail", "HTTP=200" not in outs[1] and "DIRECT=0" not in outs[1], outs[1][:200])
c.check("raw socket: refused by the jail", "SOCKET-OPEN" not in outs[2], outs[2][:200])
e.close(); time.sleep(2)
import sqlite3
db = os.path.join(c.data, "notes.sqlite3")
try:
    rows = sqlite3.connect(f"file:{db}?mode=ro", uri=True).execute("select name from sqlite_master where name like '%egress%'").fetchall()
    c.note("egress tables: " + json.dumps(rows))
    for (t,) in rows:
        c.note(f"{t}: " + json.dumps(sqlite3.connect(f"file:{db}?mode=ro", uri=True).execute(f"select * from {t} limit 5").fetchall())[:600])
except Exception as err:
    c.note(f"ledger: {err}")
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
