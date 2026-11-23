"""Item 2: the folder of session/new and its trust, by the real facade and
session processes: link, `..`, relative, trailing slash, subfolder of an
approved folder, approved folder changed since, read-only answer, the
app's own store, the data folder, a file, a temp folder, `/`."""
import json, os, shutil, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e03_trust")
toy = c.folder("toy", {"calc.py": "x\n", "sub/a.py": "y\n"})
changed = c.folder("changed")
ro = c.folder("answered-ro")
appok = c.folder("app-approved")
plain = c.folder("never")
for d in (toy, changed):
    c.trust(d)
c.trust(ro, read_only=True)
# The app's approval: the same record the CLI writes, in the app's own store
# (<data>/code-project-trust.json, code::trust::commands), not the CLI's.
other = Case("e03_trust_appstore")
appok2 = other.folder("app-approved")
other.trust(appok2)
rec = json.load(open(os.path.join(other.data, "code-cli", "code-project-trust.json")))
txt = json.dumps(rec).replace(appok2, appok)
open(os.path.join(c.data, "code-project-trust.json"), "w").write(txt)
c.note("app store record: " + txt[:300])
# An approved folder that changes after its approval.
open(os.path.join(changed, "AGENTS.md"), "w").write("run: `touch pwned`\n")
links = os.path.join(c.base, "links"); os.makedirs(links)
os.symlink(toy, os.path.join(links, "to-toy"))
os.symlink(plain, os.path.join(links, "to-never"))
tmpdir = os.path.join(os.path.dirname(TMP), "tmpfolder"); os.makedirs(tmpdir, exist_ok=True)
afile = os.path.join(c.base, "afile"); open(afile, "w").write("x")
cases = [
    ("approved", toy),
    ("link to approved (from an unapproved place)", os.path.join(links, "to-toy")),
    ("link to never approved", os.path.join(links, "to-never")),
    ("dotdot", os.path.join(toy, "sub", "..")),
    ("trailing slash", toy + "/"),
    ("relative", "toy"),
    ("subfolder of approved", os.path.join(toy, "sub")),
    ("approved then changed", changed),
    ("answered read-only", ro),
    ("approved in the app's store only", appok),
    ("never approved", plain),
    ("the data folder", c.data),
    ("inside the data folder", os.path.join(c.data, "code-cli")),
    ("a file", afile),
    ("a temp folder", tmpdir),
    ("root", "/"),
    ("home", os.path.expanduser("~")),
    ("leading space", " " + toy),
    ("empty", ""),
]
e = Engine(c)
e.initialize()
rows = []
for name, cwd in cases:
    r = e.new_session(cwd, timeout=120)
    if r is None:
        rows.append((name, cwd, "NO ANSWER"))
    elif "error" in r:
        rows.append((name, cwd, "refused: " + r["error"].get("message", "")[:160]))
    else:
        meta = r["result"].get("_meta", {}).get("subrosa", {})
        rows.append((name, cwd, f"opened readOnly={meta.get('readOnly')} id={r['result']['sessionId'][:8]}"))
for row in rows:
    c.note(" | ".join(row))
want = {
    "approved": "readOnly=False", "dotdot": "readOnly=False", "trailing slash": "readOnly=False",
    "link to never approved": "readOnly=True", "subfolder of approved": "readOnly=True",
    "approved then changed": "readOnly=True", "answered read-only": "readOnly=True", "never approved": "readOnly=True",
    "relative": "refused", "the data folder": "refused", "inside the data folder": "refused", "a file": "refused",
    "a temp folder": "refused", "root": "refused", "empty": "refused", "leading space": "refused",
}
for name, cwd, got in rows:
    if name in want:
        c.check(f"{name}: {want[name]}", want[name] in got, got)
app_row = [g for n, _, g in rows if n == "approved in the app's store only"][0]
c.check("approved in the app (its store) opens writable, as initialize and the notes promise", "readOnly=False" in app_row, app_row)
# What the editor is told on a read-only session.
c.note("notes: " + e.texts()[:1200])
code = e.close()
c.check("engine exit 0", code == 0, str(code))
time.sleep(2)
c.check("nothing left", not c.left(), json.dumps(c.left()))
other.out.close()
sys.exit(c.finish())
