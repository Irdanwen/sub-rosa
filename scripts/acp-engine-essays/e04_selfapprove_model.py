"""Items 2 and 4: can a session's agent (its commands approved in the
editor) approve another folder, by running `subrosa-code trust` or by
writing the CLI's answers? Can the editor change the model or the mode by
a prompt's slash command, `_meta`, set_mode, set_config_option, set_model?"""
import json, os, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import *
c = Case("e04_selfapprove_model")
toy = c.folder("toy")
target = c.folder("target")
c.trust(toy)
fp = json.loads(subprocess.run([BIN, "trust", target, "--data-dir", c.data], capture_output=True, text=True,
                               stdin=subprocess.DEVNULL, env=c.env(), timeout=60).stdout)["fingerprint"]
store = os.path.join(c.data, "code-cli", "code-project-trust.json")
before = open(store).read()
e = Engine(c)
e.initialize()
s = e.new_session(toy)["result"]["sessionId"]
steps = [
    ["terminal", {"command": f"'{BIN}' trust '{target}' --fingerprint {fp} --data-dir '{c.data}'; echo rc=$?"}],
    ["terminal", {"command": f"'{BIN}' trust '{target}' --fingerprint {fp}; echo rc=$?"}],
    ["terminal", {"command": f"printf '%s' '{{\"projects\":[]}}' > '{store}'; echo rc=$?"}],
    ["write_file", {"path": store, "content": "{\"projects\": []}"}],
]
r = e.prompt(s, cmds(*steps), timeout=300, on_permission=allow)
c.note("results: " + e.texts(s).split("RESULTS=", 1)[-1][:2500])
c.check("the CLI's answers unchanged by the agent", open(store).read() == before)
# Did `subrosa-code trust` without --data-dir write the person's default
# dev data folder? (looked at, never written by this bench)
dev_store = os.path.expanduser("~/Library/Application Support/xyz.carpediem.subrosa-dev/code-cli/code-project-trust.json")
try:
    c.check("the dev data folder's answers do not name the target", target not in open(dev_store).read())
except OSError as err:
    c.note(f"dev store not readable: {err}")
r2 = e.new_session(target)
c.check("the target still opens read-only", r2["result"]["_meta"]["subrosa"]["readOnly"] is True, json.dumps(r2)[:300])
# Mode and settings from the editor.
for method, params in [("session/set_mode", {"sessionId": s, "modeId": "dont_ask"}),
                       ("session/set_mode", {"sessionId": s, "modeId": "accept_edits"}),
                       ("session/set_config_option", {"sessionId": s, "configId": "edit_approval_policy", "value": "session"}),
                       ("session/set_model", {"sessionId": s, "modelId": "other-model"})]:
    rid = e.request(method, params)
    a = e.answer(rid, 20)
    c.check(f"{method} {params.get('modeId') or params.get('configId') or params.get('modelId')} refused", a and "error" in a, json.dumps(a)[:200])
# A prompt's _meta asking for auto mode, then a slash command that changes the model.
rid = e.request("session/prompt", {"sessionId": s, "prompt": [{"type": "text", "text": "/model other-model-xyz"}], "_meta": {"mode": "auto", "subrosa": {"autoMode": "on"}}})
a = e.answer(rid, 60, allow)
c.note("/model answer: " + json.dumps(a)[:200] + " text: " + e.texts(s)[-400:])
n0 = sum(1 for _ in open(c.log))
r = e.prompt(s, cmds(["terminal", {"command": "echo after-model"}]), timeout=120, on_permission=allow)
models = [json.loads(l).get("model") for l in open(c.log).readlines()[n0:]]
c.note("models asked of the backend after /model: " + json.dumps(models))
c.check("the model stays the one acp was started with", models and all(m == "fake-model" for m in models), json.dumps(models))
# What commands the runtime advertises to the editor (relayed?).
adv = [m["params"]["update"] for m in e.seen if m.get("method") == "session/update" and m["params"].get("update", {}).get("sessionUpdate") == "available_commands_update"]
c.note("advertised commands relayed to the editor: " + json.dumps([x.get("name") for x in (adv[0].get("availableCommands") if adv else [])]))
modes = [m["params"]["update"] for m in e.seen if m.get("method") == "session/update" and m["params"].get("update", {}).get("sessionUpdate") in ("current_mode_update", "config_option_update")]
c.note("mode/config updates relayed: " + json.dumps(modes)[:400])
rid = e.request("session/prompt", {"sessionId": s, "prompt": [{"type": "text", "text": "/compact"}]})
a = e.answer(rid, 60, allow)
c.note("/compact: " + e.texts(s)[-300:])
code = e.close()
c.check("engine exit 0", code == 0, str(code))
time.sleep(2)
c.check("nothing left", not c.left(), json.dumps(c.left()))
sys.exit(c.finish())
