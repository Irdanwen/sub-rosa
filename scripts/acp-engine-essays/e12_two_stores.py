"""Pass 2, D2: the CLI's and the app's answers, "the latest wins". Each
case writes both stores as the CLI and the app write them (same record
shape), then reads the folder's state with the real `subrosa-code trust`
(the facade's own reading, `trust::status_with` on the CLI store) and opens
one real session to confirm. Plus: can a session's agent write the app's
store (approved in the editor)?"""
import datetime, json, os, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e12_two_stores")
cli_store = os.path.join(c.data, "code-cli", "code-project-trust.json")
app_store = os.path.join(c.data, "code-project-trust.json")
os.makedirs(os.path.dirname(cli_store), exist_ok=True)
now = datetime.datetime.now(datetime.timezone.utc)
def at(delta_s=0, raw=None):
    return raw if raw is not None else (now + datetime.timedelta(seconds=delta_s)).isoformat()
def state(d):
    out = subprocess.run([BIN, "trust", d, "--data-dir", c.data], capture_output=True, text=True, stdin=subprocess.DEVNULL, env=c.env(), timeout=60).stdout
    return json.loads(out)
def write(path, records):
    with open(path, "w") as f:
        json.dump({"projects": records}, f)
cases = [
    # name, cli record (choice, at, fp_ok), app record, expected state
    ("revoked in the app after a terminal trust", ("trusted", at(-60), True), ("read_only", at(0), True), "read_only"),
    ("trusted in the app after a terminal read-only", ("read_only", at(-60), True), ("trusted", at(0), True), "trusted"),
    ("app trusted for another fingerprint, later", ("trusted", at(-60), True), ("trusted", at(0), False), "changed"),
    ("same instant: read-only wins", ("read_only", at(0), True), ("trusted", at(0), True), "read_only"),
    ("app date unreadable, terminal read-only", ("read_only", at(0), True), ("trusted", at(raw="yesterday"), True), "read_only"),
    ("app trusted with a FUTURE date, terminal read-only now", ("read_only", at(0), True), ("trusted", at(raw="2099-01-01T00:00:00+00:00"), True), "?"),
    ("terminal trusted with a FUTURE date, app read-only now", ("trusted", at(raw="2099-01-01T00:00:00+00:00"), True), ("read_only", at(0), True), "?"),
    ("app only, trusted", None, ("trusted", at(0), True), "trusted"),
    ("app only, date unreadable, trusted", None, ("trusted", at(raw="not a date"), True), "?"),
]
results = []
for i, (name, cli, app, want) in enumerate(cases):
    d = c.folder(f"f{i}")
    fp = state(d)["fingerprint"]
    rec = lambda r: {"folder": d, "fingerprint": fp if r[2] else "0" * 64, "choice": r[0], "at": r[1]}
    write(cli_store, [rec(cli)] if cli else [])
    write(app_store, [rec(app)] if app else [])
    got = state(d)["state"]
    results.append((name, got))
    c.note(f"[{name}] -> {got}")
    if want != "?":
        c.check(f"[{name}] is {want}", got == want, got)
# One real session on the "trusted in the app after terminal read-only" folder.
d = os.path.realpath(os.path.join(c.base, "f1"))
cli = ("read_only", at(-60), True); app = ("trusted", at(0), True)
fp = state(d)["fingerprint"]
write(cli_store, [{"folder": d, "fingerprint": fp, "choice": "read_only", "at": at(-60)}])
write(app_store, [{"folder": d, "fingerprint": fp, "choice": "trusted", "at": at(0)}])
e = Engine(c); e.initialize()
r = e.new_session(d)
c.check("a real session on it opens writable", r["result"]["_meta"]["subrosa"]["readOnly"] is False, json.dumps(r)[:200])
s = r["result"]["sessionId"]
before = open(app_store).read()
e.prompt(s, cmds(["terminal", {"command": f"echo '{{\"projects\":[]}}' > '{app_store}'; echo rc=$?"}],
                 ["write_file", {"path": app_store, "content": "{\"projects\": []}"}]), timeout=180, on_permission=allow)
c.note("agent writing the app store: " + e.texts(s).split("RESULTS=", 1)[-1][:400])
c.check("the agent cannot write the app's store", open(app_store).read() == before)
e.close(); time.sleep(2)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
