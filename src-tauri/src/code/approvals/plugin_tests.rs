//! The plugin's side of an approval answered from the phone (lot C6.2), in
//! a real Python, with the runtime's approval queue and the desk's gateway
//! stood in by modules of the same shape (`tools.approval`: its lock, its
//! queues of entries; `tui_gateway.server`: its sessions and `_emit`), and
//! the app's answers given by a stand-in of `_ask`. What it must hold: an
//! approval opens only for the call the rules asked about, under their key,
//! when it is the one entry waiting in its session; a decision is handed to
//! exactly that entry, never to the next one of the session; and the
//! runtime's end is told with the decision it applied, or none.
use std::path::PathBuf;
use std::process::Command;

const SCRIPT: &str = r#"
import importlib.util, sys, threading, time, types
spec = importlib.util.spec_from_file_location("subrosa_code", sys.argv[1])
plugin = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plugin)

ra = types.ModuleType("tools.approval")
ra._lock = threading.Lock()
ra._gateway_queues = {}
class Entry:
    __slots__ = ("event", "data", "result", "reason")
    def __init__(self, data):
        self.event = threading.Event()
        self.data = data
        self.result = None
        self.reason = None
tools = sys.modules.setdefault("tools", types.ModuleType("tools"))
tools.approval = ra
sys.modules["tools.approval"] = ra
gw = types.ModuleType("tui_gateway.server")
gw._sessions = {"sid1": {"session_key": "key1"}}
emitted = []
gw._emit = lambda event, sid, payload: emitted.append((event, sid, payload))
pkg = types.ModuleType("tui_gateway")
pkg.server = gw
sys.modules["tui_gateway"] = pkg
sys.modules["tui_gateway.server"] = gw

calls = []
answers = {}
def fake_ask(path, body, timeout, warning=None):
    calls.append((path, body))
    answer = answers.get(path)
    return answer(body) if answer else None
plugin._ask = fake_ask
plugin.lineage = lambda session, strict=False: []
plugin.APPROVAL_RETRY_S = 0.01

PK = "plugin_rule:subrosa_rule:0123456789abcdef"
REQ = "6f1d2c3b-4a59-4e6f-8a7b-9c0d1e2f3a4b"
def opened():
    return [c for c in calls if c[0] == "/approvals/open"]
def ask(call):
    plugin._remember_asked(call, "sess", "0123456789abcdef")

# The digest of the full arguments is canonical.
assert plugin.full_digest({"b": 1, "a": [1, 2]}) == plugin.full_digest({"a": [1, 2], "b": 1})
assert plugin.full_digest({"a": 1}) != plugin.full_digest({"a": 2})
assert len(plugin.full_digest({})) == 64

# A call the rules never asked about opens nothing.
e = Entry({"pattern_key": PK})
ra._gateway_queues["key1"] = [e]
plugin._approval_opened(pattern_key=PK, session_key="key1", tool_call_id="c0")
assert not opened(), "never asked"

# Asked, but the runtime waits under another rule's key: nothing.
ask("c1")
plugin._approval_opened(pattern_key="plugin_rule:subrosa_rule:ffffffffffffffff", session_key="key1", tool_call_id="c1")
assert not opened(), "another key"

# Two entries waiting in the session: which is this call's cannot be told.
ask("c2")
ra._gateway_queues["key1"] = [Entry({"pattern_key": PK}), e]
plugin._approval_opened(pattern_key=PK, session_key="key1", tool_call_id="c2")
assert not opened(), "ambiguous"

# The one entry of the session, a supervised run: the request opens, the
# desk's card carries its id, the accepted decision is handed to exactly
# that entry, the card is told, and the end says which decision it was.
ra._gateway_queues["key1"] = [e]
answers["/approvals/open"] = lambda body: {"supervised": True, "request_id": REQ}
sequence = [{"open": True, "decision": None}, {"open": True, "decision": "once", "decision_id": "d1"}]
answers["/approvals/await"] = lambda body: sequence.pop(0)
answers["/approvals/close"] = lambda body: {"closed": True}
ask("c3")
plugin._approval_opened(pattern_key=PK, session_key="key1", tool_call_id="c3")
assert opened()[-1][1]["tool_call_id"] == "c3"
assert opened()[-1][1]["rule_key"] == "subrosa_rule:0123456789abcdef"
assert e.data["request_id"] == REQ
assert e.event.wait(5), "handed over"
assert e.result == "once"
assert "key1" not in ra._gateway_queues
assert emitted[-1][0] == "approval.response" and emitted[-1][2]["request_id"] == REQ
plugin._approval_closed(tool_call_id="c3", choice="once")
closed = [c for c in calls if c[0] == "/approvals/close"][-1][1]
assert closed == {"request_id": REQ, "choice": "once", "phone_decision": "d1"}, closed

# The desk answered first: the runtime took the entry. The decision that
# comes after touches nothing, not the next approval of the session.
e2 = Entry({"pattern_key": PK})
ra._gateway_queues["key1"] = [e2]
def slow(body):
    time.sleep(0.02)
    return {"open": True, "decision": None}
answers["/approvals/await"] = slow
ask("c4")
plugin._approval_opened(pattern_key=PK, session_key="key1", tool_call_id="c4")
with ra._lock:
    ra._gateway_queues.pop("key1")
e2.result = "deny"
e2.event.set()
e3 = Entry({"pattern_key": PK})
ra._gateway_queues["key1"] = [e3]
assert plugin.hand_over("c4", "once", "d2") is False
assert e3.result is None and not e3.event.is_set()
assert e2.result == "deny"
plugin._approval_closed(tool_call_id="c4", choice="deny")
closed = [c for c in calls if c[0] == "/approvals/close"][-1][1]
assert closed["phone_decision"] is None and closed["choice"] == "deny"

# Only "once" or "deny" is ever handed over.
ra._gateway_queues["key1"] = [e3]
answers["/approvals/await"] = slow
ask("c5")
plugin._approval_opened(pattern_key=PK, session_key="key1", tool_call_id="c5")
assert plugin.hand_over("c5", "always", "d3") is False
assert e3.result is None

# No desk card to retire: no hand-over (a stale card could answer the next).
gw._sessions.clear()
assert plugin.hand_over("c5", "once", "d3") is False
assert e3.result is None
plugin._approval_closed(tool_call_id="c5", choice="timeout")
gw._sessions["sid1"] = {"session_key": "key1"}

# The app says the run is not supervised: nothing waits.
answers["/approvals/open"] = lambda body: {"supervised": False}
before = len(plugin._phone_links)
ask("c6")
plugin._approval_opened(pattern_key=PK, session_key="key1", tool_call_id="c6")
assert len(plugin._phone_links) == before

# The pinned runtime fires its approval hooks without the call's id, on the
# thread that ran `pre_tool_call`: the call this thread asked about is the
# one, and the end is the approval this thread opened.
e7 = Entry({"pattern_key": PK})
ra._gateway_queues["key1"] = [e7]
answers["/approvals/open"] = lambda body: {"supervised": True, "request_id": REQ}
answers["/approvals/await"] = lambda body: {"open": True, "decision": "deny", "decision_id": "d7"}
ask("c7")
plugin._approval_opened(pattern_key=PK, session_key="key1", tool_call_id="")
assert opened()[-1][1]["tool_call_id"] == "c7"
assert e7.event.wait(5) and e7.result == "deny"
plugin._approval_closed(choice="deny")
closed = [c for c in calls if c[0] == "/approvals/close"][-1][1]
assert closed == {"request_id": REQ, "choice": "deny", "phone_decision": "d7"}, closed
# A call asked about on another thread is not this thread's.
done = threading.Event()
threading.Thread(target=lambda: (ask("c8"), done.set())).start()
done.wait(5)
count = len(opened())
ra._gateway_queues["key1"] = [Entry({"pattern_key": PK})]
plugin._approval_opened(pattern_key=PK, session_key="key1", tool_call_id="")
assert len(opened()) == count, "another thread's call"
ra._gateway_queues.pop("key1", None)

# A runtime without the internals this relies on: the desk alone answers.
saved = ra._gateway_queues
del ra._gateway_queues
assert plugin.sole_entry("key1", PK) is None
ra._gateway_queues = saved
print("OK")
"#;

#[test]
fn the_plugin_hands_a_decision_to_exactly_its_call() {
    if !crate::test_python::python3_available("the code plugin's phone approvals") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let plugin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/hermes/subrosa_code.py");
    let python =
        crate::code::toolchain::which_in("python3", &std::env::var_os("PATH").unwrap_or_default())
            .unwrap_or_else(|| PathBuf::from("python3"));
    let output = Command::new(python)
        .arg("-I")
        .arg("-c")
        .arg(SCRIPT)
        .arg(&plugin)
        .env("HERMES_HOME", dir.path())
        .env("HOME", dir.path())
        .env_remove(crate::code::service::COORDS_ENV)
        .current_dir(dir.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.trim_end().ends_with("OK"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// What the plugin relies on in the pinned runtime, read in its source (no
/// runtime started): the hooks and their call id, the approval queue and
/// its entries, the timeout read at each wait, the desk's sessions and its
/// emitter. A bump that drops one makes this fail before the phone silently
/// stops answering (the plugin would leave every approval to the desk).
#[test]
#[ignore = "needs the installed runtime (SUBROSA_HERMES_RUNTIME)"]
fn the_pinned_runtime_has_what_phone_approvals_rely_on() {
    let runtime = std::env::var_os("SUBROSA_HERMES_RUNTIME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap())
                .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime")
        });
    let read = |path: &str| {
        std::fs::read_to_string(runtime.join("hermes-agent").join(path))
            .unwrap_or_else(|e| panic!("{path}: {e}"))
    };
    let approval = read("tools/approval.py");
    for needle in [
        "_gateway_queues: dict",
        "_lock",
        "class _ApprovalEntry",
        "\"event\", \"data\", \"result\"",
        "kwargs.setdefault(\"tool_call_id\"",
        "\"pre_approval_request\"",
        "\"post_approval_response\"",
        "_get_approval_config().get(\"timeout\"",
        "entry = _ApprovalEntry(approval_data)",
    ] {
        assert!(approval.contains(needle), "tools/approval.py lost {needle}");
    }
    // The entry is queued, then the hook fires, then the card is sent with
    // the same dict: the request id written by the hook reaches the card.
    let queued = approval.find("_gateway_queues.setdefault(session_key, []).append(entry)");
    let hooked = approval.find("\"pre_approval_request\",\n        command=command");
    let notified = approval.find("notify_cb(approval_data)");
    assert!(
        matches!((queued, hooked, notified), (Some(q), Some(h), Some(n)) if q < h && h < n),
        "the order queue, hook, card changed"
    );
    let plugins = read("hermes_cli/plugins.py");
    assert!(
        plugins.contains("\"pre_approval_request\"")
            && plugins.contains("\"post_approval_response\"")
    );
    let gateway = read("tui_gateway/server.py");
    for needle in [
        "_sessions: dict",
        "def _emit(event: str, sid: str",
        "\"session_key\"",
    ] {
        assert!(
            gateway.contains(needle),
            "tui_gateway/server.py lost {needle}"
        );
    }
}

/// The plugin in the pinned runtime's own Python, against its real approval
/// wait (`_await_gateway_decision`) and its real hooks: the call asked about
/// on this thread opens, the app's decision releases exactly that wait with
/// the choice, and the end reports it. The runtime is imported, not started;
/// only the app's answers and the desk's gateway are stood in.
#[test]
#[ignore = "needs the installed runtime (SUBROSA_HERMES_RUNTIME)"]
fn the_plugin_releases_the_pinned_runtimes_own_wait() {
    let runtime = std::env::var_os("SUBROSA_HERMES_RUNTIME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap())
                .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime")
        });
    let agent = runtime.join("hermes-agent");
    let python = agent.join("venv/bin/python3");
    assert!(python.exists(), "no runtime at {}", runtime.display());
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join("config.yaml"),
        "approvals:\n  mode: manual\n  timeout: 20\n",
    )
    .unwrap();
    let script = r#"
import importlib.util, sys, threading, types
sys.path.insert(0, sys.argv[2])
gw = types.ModuleType("tui_gateway.server")
gw._sessions = {"sid1": {"session_key": "key1"}}
emitted = []
gw._emit = lambda event, sid, payload: emitted.append((event, payload))
pkg = types.ModuleType("tui_gateway"); pkg.server = gw
sys.modules["tui_gateway"] = pkg; sys.modules["tui_gateway.server"] = gw
from tools import approval
from hermes_cli.plugins import get_plugin_manager
spec = importlib.util.spec_from_file_location("subrosa_code", sys.argv[1])
plugin = importlib.util.module_from_spec(spec); spec.loader.exec_module(plugin)
manager = get_plugin_manager()
manager._hooks.setdefault("pre_approval_request", []).append(plugin._approval_opened)
manager._hooks.setdefault("post_approval_response", []).append(plugin._approval_closed)
REQ = "6f1d2c3b-4a59-4e6f-8a7b-9c0d1e2f3a4b"
calls = []
def fake_ask(path, body, timeout, warning=None):
    calls.append((path, body))
    if path == "/approvals/open":
        return {"supervised": True, "request_id": REQ}
    if path == "/approvals/await":
        return {"open": True, "decision": "once", "decision_id": "d1"}
    return {"closed": True}
plugin._ask = fake_ask
plugin.lineage = lambda session, strict=False: []
seen = []
def notify(data):
    seen.append(dict(data))
result = {}
def agent_thread():
    plugin._remember_asked("call_real", "sess", "0123456789abcdef")
    result.update(approval._await_gateway_decision(
        "key1", notify,
        {"command": "<terminal> (plugin approval rule)", "pattern_key": "plugin_rule:subrosa_rule:0123456789abcdef",
         "pattern_keys": ["plugin_rule:subrosa_rule:0123456789abcdef"], "description": "x", "allow_permanent": True}))
t = threading.Thread(target=agent_thread); t.start(); t.join(15)
assert not t.is_alive(), "the wait was not released"
assert result.get("resolved") is True and result.get("choice") == "once", result
assert seen and seen[0].get("request_id") == REQ, seen
opens = [b for p, b in calls if p == "/approvals/open"]
assert opens and opens[0]["tool_call_id"] == "call_real", calls
closes = [b for p, b in calls if p == "/approvals/close"]
assert closes == [{"request_id": REQ, "choice": "once", "phone_decision": "d1"}], closes
assert emitted and emitted[-1][1]["request_id"] == REQ
assert not approval._gateway_queues.get("key1")
print("OK")
"#;
    let output = Command::new(&python)
        .arg("-c")
        .arg(script)
        .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/hermes/subrosa_code.py"))
        .arg(&agent)
        .env("HERMES_HOME", home.path())
        .env("HOME", home.path())
        .env_remove(crate::code::service::COORDS_ENV)
        .current_dir(home.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.trim_end().ends_with("OK"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
