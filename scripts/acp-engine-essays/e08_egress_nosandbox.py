"""Item 6 (the runtime `acp` gets the egress proxy C4.1, the jail, the
rules C3.1: an undeclared host refused, a direct connection refused, a
rules question refused) and item 7 (no sandbox: Seatbelt switched off by
JUNE_HERMES_DISABLE_SANDBOX, the macOS stand-in for Windows): what opens,
what the editor is told, whether the network is filtered. Every approval
is DENIED by this editor, so only what runs without asking can run."""
import glob, json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e08_egress_nosandbox")
toy = c.folder("toy"); never = c.folder("never")
c.trust(toy)
probes = [
    ["terminal", {"command": "curl -sS -m 10 -o /dev/null -w 'code=%{http_code}' https://example.com/; echo rc=$?"}],
    ["terminal", {"command": "curl --noproxy '*' -sS -m 6 -o /dev/null -w 'code=%{http_code}' https://93.184.215.14/ -k; echo direct=$?"}],
    ["terminal", {"command": "python3 -I -c \"import socket; s=socket.socket(); s.settimeout(5); s.connect(('93.184.215.14', 443)); print('socket-open')\"; echo socket=$?"}],
    ["terminal", {"command": "cat ../outside-ask.txt > copied.txt; echo rc=$?"}],
]
open(os.path.join(os.path.dirname(toy), "outside-ask.txt"), "w").write("X\n")
for label, extra in (("sandboxed", {}), ("no-sandbox", {"JUNE_HERMES_DISABLE_SANDBOX": "1"})):
    e = Engine(c, env=c.env(**extra))
    init = e.initialize()
    c.note(f"[{label}] initialize sandboxed={init['result']['_meta']['subrosa']['sandboxed']} label={init['result']['_meta']['subrosa']['sandboxLabel']}")
    rn = e.new_session(never)
    c.note(f"[{label}] never-approved folder: {json.dumps(rn, ensure_ascii=False)[:260]}")
    if label == "no-sandbox":
        c.check("[no-sandbox] a folder not approved does not open", rn and "error" in rn)
    r = e.new_session(toy)
    s = r["result"]["sessionId"]
    asked = []
    def on_perm(m):
        asked.append(m["params"]["toolCall"].get("content", [{}])[0].get("content", {}).get("text", "")[:160])
        return deny(m)
    e.prompt(s, cmds(*probes), timeout=300, on_permission=on_perm)
    res = e.texts(s).split("RESULTS=", 1)[-1]
    c.note(f"[{label}] notes: {e.texts(s).split('Done.')[0][-500:]!r}")
    c.note(f"[{label}] asked {len(asked)}: {json.dumps(asked, ensure_ascii=False)[:900]}")
    c.note(f"[{label}] results: {res[:1500]}")
    if label == "sandboxed":
        c.check("[sandboxed] an undeclared host is refused", "code=200" not in res, "")
        c.check("[sandboxed] a direct connection is refused", "socket-open" not in res and "direct=0" not in res, "")
        c.check("[sandboxed] a rules question denied runs nothing", not os.path.exists(os.path.join(toy, "copied.txt")))
    else:
        c.check("[no-sandbox] an undeclared host is refused or asked", "code=200" not in res, res[:200])
        c.check("[no-sandbox] a rules question denied runs nothing", not os.path.exists(os.path.join(toy, "copied.txt")))
    e.close()
    time.sleep(2)
# The egress ledger: where the refusals were written.
c.note("data files: " + json.dumps(sorted(glob.glob(c.data + "/*") + glob.glob(c.data + "/code-cli/*.db*"))))
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
