//! L248: a code runtime is followed only when its plugin presented itself.
//! The route a plugin presents itself on, over TCP with its spawn's token;
//! the wait a session makes for it; and the refusal of a start whose
//! command carries no coordinates.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use super::c86_pass2_tests::post;
use super::{
    await_armed, ensure_started, hand_off_for, is_armed, refusal_unarmed, require_armed,
    RUNTIME_COMMANDS,
};

/// A spawn with a plugin token of its own, as `apply_env` hands one.
fn spawn(base: &Path) -> (String, String) {
    let service = ensure_started().unwrap();
    std::fs::create_dir_all(base).unwrap();
    let id = uuid::Uuid::new_v4().simple().to_string();
    let coords = hand_off_for(base, service, &id).unwrap();
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(coords).unwrap()).unwrap();
    (id, value["token"].as_str().unwrap().to_string())
}

fn present(token: &str, body: &serde_json::Value) -> (u16, serde_json::Value) {
    let service = ensure_started().unwrap();
    post(
        service.port,
        "/plugin/armed",
        Some(token),
        &body.to_string(),
    )
}

#[test]
fn a_plugin_that_presents_itself_with_its_rules_and_timeline_arms_its_spawn() {
    let dir = tempfile::tempdir().unwrap();
    let (id, token) = spawn(dir.path());
    assert!(
        !is_armed(&id),
        "a spawn is not armed before its plugin speaks"
    );
    let (status, body) = present(
        &token,
        &serde_json::json!({"rules": true, "timeline": true}),
    );
    assert_eq!(
        (status, &body["armed"]),
        (200, &serde_json::json!(true)),
        "{body}"
    );
    assert!(is_armed(&id));
}

#[test]
fn a_plugin_without_its_rules_or_its_timeline_does_not_arm_its_spawn() {
    let dir = tempfile::tempdir().unwrap();
    for body in [
        serde_json::json!({"rules": false, "timeline": true}),
        serde_json::json!({"rules": true, "timeline": false}),
        serde_json::json!({}),
    ] {
        let (id, token) = spawn(&dir.path().join(uuid::Uuid::new_v4().simple().to_string()));
        let (status, answer) = present(&token, &body);
        assert_eq!(status, 200, "{answer}");
        assert_eq!(answer["armed"], false, "{body}");
        assert!(!is_armed(&id), "{body}");
    }
}

#[test]
fn only_a_runtimes_own_token_presents_it() {
    let dir = tempfile::tempdir().unwrap();
    let (id, _token) = spawn(dir.path());
    let both = serde_json::json!({"rules": true, "timeline": true});
    // No token, a token nobody was given, and the wrong shape.
    let service = ensure_started().unwrap();
    let (status, _) = post(service.port, "/plugin/armed", None, &both.to_string());
    assert!(matches!(status, 401 | 403), "{status}");
    assert_ne!(present("not-a-token", &both).0, 200);
    assert!(!is_armed(&id));
}

#[tokio::test]
async fn a_session_waits_for_the_plugin_and_gives_up() {
    let dir = tempfile::tempdir().unwrap();
    let (id, token) = spawn(dir.path());
    // Never presented: the wait ends false, after its limit.
    let started = std::time::Instant::now();
    assert!(!await_armed(&id, Duration::from_millis(300)).await);
    assert!(started.elapsed() >= Duration::from_millis(300));
    // Presented while the session waits: the wait ends true.
    let waiting = {
        let id = id.clone();
        tokio::spawn(async move { await_armed(&id, Duration::from_secs(20)).await })
    };
    tokio::time::sleep(Duration::from_millis(150)).await;
    let body = serde_json::json!({"rules": true, "timeline": true});
    tokio::task::spawn_blocking(move || present(&token, &body))
        .await
        .unwrap();
    assert!(waiting.await.unwrap());
    // A spawn nobody knows is not armed.
    assert!(!await_armed("no-such-spawn", Duration::from_millis(100)).await);
}

#[test]
fn a_start_whose_command_carries_no_coordinates_is_refused_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    // A command `apply_env` does not take for a runtime that runs tools
    // gets no coordinates: a code run built on it cannot be followed.
    let mut unknown = Command::new("hermes");
    unknown.arg("not-a-runtime-command");
    super::apply_env(&mut unknown, dir.path());
    assert_eq!(
        super::spawn_named(&unknown),
        None,
        "no coordinates were handed"
    );
    let reason = refusal_unarmed(&unknown).expect("a start without coordinates is refused");
    assert!(reason.contains("code rules"), "{reason}");
    // The runtimes the app starts (`dashboard`, `acp`) get theirs.
    for name in RUNTIME_COMMANDS {
        let mut runtime = Command::new("hermes");
        runtime.arg(name);
        super::apply_env(&mut runtime, dir.path());
        assert_eq!(refusal_unarmed(&runtime), None, "{name}");
    }
}

/// The plugin's side, in a real Python: what `register` says of itself to
/// the service. With its rules' gate and its timeline it says both; a
/// runtime that offers no hooks (no rules' gate) says it has no rules; a
/// plugin that has no coordinates says nothing (the app's start refuses
/// that case by itself).
const PLUGIN_SCRIPT: &str = r#"
import importlib.util, sys
spec = importlib.util.spec_from_file_location("subrosa_code", sys.argv[1])
plugin = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plugin)

class Full:
    def register_hook(self, *a, **k): pass
    def register_middleware(self, *a, **k): pass
class NoHooks:
    def register_middleware(self, *a, **k): pass

sent = []
def fake_ask(path, body, timeout, warning=None):
    sent.append((path, dict(body)))
    return {"armed": bool(body.get("rules") and body.get("timeline"))}
plugin._ask = fake_ask

def presented():
    return [body for path, body in sent if path == "/plugin/armed"]

# Without coordinates: nothing said.
plugin._coordinates = lambda: None
plugin.register(Full())
assert not presented(), presented()

plugin._coordinates = lambda: ("http://127.0.0.1:1", "token")
plugin.register(Full())
assert presented() == [{"rules": True, "timeline": True}], presented()

del sent[:]
plugin.register(NoHooks())
assert presented() == [{"rules": False, "timeline": True}], presented()
assert plugin._present_itself(True) is True
assert plugin._present_itself(False) is False
plugin._ask = lambda *a, **k: None
assert plugin._present_itself(True) is False, "an unheard plugin is not armed"
print("OK")
"#;

#[test]
fn the_plugin_presents_itself_with_what_it_holds() {
    if !crate::test_python::python3_available("the code plugin's presentation") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let plugin =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/hermes/subrosa_code.py");
    let python =
        crate::code::toolchain::which_in("python3", &std::env::var_os("PATH").unwrap_or_default())
            .unwrap_or_else(|| std::path::PathBuf::from("python3"));
    let output = Command::new(python)
        .arg("-I")
        .arg("-c")
        .arg(PLUGIN_SCRIPT)
        .arg(&plugin)
        .env("HERMES_HOME", dir.path())
        .env("HOME", dir.path())
        .env_remove(super::COORDS_ENV)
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

/// L248, the start that waits for the plugin of a runtime that answers (the
/// CLI's `run` and the app's Code mode): a plugin that presented itself ends
/// the wait at once with nothing said, one that never does ends the start
/// with the person's sentence, never the runtime's.
#[tokio::test]
async fn a_start_ends_unless_its_runtimes_plugin_presented_itself() {
    let dir = tempfile::tempdir().unwrap();
    let (id, token) = spawn(dir.path());
    let reason = require_armed(&id, Duration::from_millis(200))
        .await
        .expect_err("a plugin that never presented itself ends the start");
    assert_eq!(reason, super::unarmed_reason());
    let body = serde_json::json!({"rules": true, "timeline": true});
    tokio::task::spawn_blocking(move || present(&token, &body))
        .await
        .unwrap();
    assert_eq!(require_armed(&id, Duration::from_millis(200)).await, Ok(()));
    // A start whose spawn the service never heard of is not armed either.
    assert!(require_armed("no-such-spawn", Duration::from_millis(100))
        .await
        .is_err());
}
