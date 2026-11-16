//! The diagnostics Claude Code reads after an edit (lot C4.3): a
//! `PostToolUse` hook of the injected settings runs [`SCRIPT`] in the
//! engine's jail, which reads the formatter plan the APP wrote for that
//! call and runs the project's formatter on the file in check mode (the
//! file on standard input, its formatted text on standard output, the file
//! itself never written). What the formatter says reaches the model as
//! the hook's `additionalContext`: a syntax error it reports, or "this
//! file is not formatted as the project formats".
//!
//! The split is Hermes' (ADR-0125 addendum): the app decides which
//! formatter applies (`checks::formatter_for`, it reads only), the jail
//! runs it. A plan is written by the client when it allows an edit,
//! before its answer, into a folder the jail can read and never write
//! ([`plans_dir`], beside the engine's home state): a plan the engine
//! could write would run a program no rule judged. A project formatter
//! (`Trust::Project`, the folder's own code) is planned only in a trusted
//! folder, as the rules allow the project's code only there.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::code::checks::{FormatterPlan, Trust};

/// The hook's program, run by `node <script> <plans dir>`. It exits 0
/// whatever happens: a diagnostic is advice, never a refusal.
pub const SCRIPT: &str = r#"// Sub Rosa: diagnostics after an edit (lot C4.3). Written by the app.
import { readFileSync, existsSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { join } from "node:path";
const dir = process.argv[2];
const quit = () => process.exit(0);
let ask;
try { ask = JSON.parse(readFileSync(0, "utf8")); } catch { quit(); }
const id = String((ask && ask.tool_use_id) || "");
if (!dir || !/^[A-Za-z0-9_-]{1,128}$/.test(id)) quit();
const planPath = join(dir, id + ".json");
if (!existsSync(planPath)) quit();
let plan;
try { plan = JSON.parse(readFileSync(planPath, "utf8")); } catch { quit(); }
if (!plan || !Array.isArray(plan.argv) || plan.argv.length === 0) quit();
let current;
try { current = readFileSync(plan.path); } catch { quit(); }
const ran = spawnSync(plan.argv[0], plan.argv.slice(1), {
  cwd: plan.cwd, input: current, timeout: 20000, maxBuffer: 16 * 1024 * 1024,
});
let note = null;
if (ran.error) {
  note = `${plan.formatter} could not run on ${plan.path}: ${ran.error.code || ran.error.message}`;
} else if (ran.status !== 0) {
  const said = String(ran.stderr || "").split("\n").slice(0, 40).join("\n").slice(0, 4000);
  note = `${plan.formatter} reports a problem in ${plan.path}:\n${said}`;
} else if (!Buffer.from(ran.stdout || "").equals(current)) {
  note = `${plan.path} is not formatted as the project formats it (${plan.formatter}).`;
}
if (note) {
  process.stdout.write(JSON.stringify({ hookSpecificOutput: {
    hookEventName: "PostToolUse", additionalContext: note } }));
}
quit();
"#;

/// The folder of a run's plans: under the engine's home, not one of the
/// state folders its jail may write (`RUNTIME_STATE_DIRS`).
#[must_use]
pub fn plans_dir(engine_home: &Path) -> PathBuf {
    engine_home.join("plans")
}

/// The script's path, beside the plans and as unwritable to the jail.
#[must_use]
pub fn script_path(engine_home: &Path) -> PathBuf {
    engine_home.join("diagnostics.mjs")
}

/// Writes the script and an empty plans folder (the app's, from outside
/// the jail), written new, never through a link.
pub fn install(engine_home: &Path) -> std::io::Result<()> {
    let dir = plans_dir(engine_home);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::create_dir_all(&dir)?;
    let script = script_path(engine_home);
    let _ = std::fs::remove_file(&script);
    std::fs::write(&script, SCRIPT)
}

/// The hook's command line.
#[must_use]
pub fn command(node: &Path, engine_home: &Path) -> String {
    format!(
        "{} {} {}",
        shell_quote(&node.to_string_lossy()),
        shell_quote(&script_path(engine_home).to_string_lossy()),
        shell_quote(&plans_dir(engine_home).to_string_lossy())
    )
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Whether a plan may be written for this folder: a project formatter only
/// when the folder is trusted.
#[must_use]
pub fn plannable(plan: &FormatterPlan, trusted: bool) -> bool {
    plan.trust == Trust::Toolchain || trusted
}

/// Writes the plan of `call_id` (an id the script accepts, or nothing).
pub fn write_plan(engine_home: &Path, call_id: &str, plan: &FormatterPlan) -> std::io::Result<()> {
    if call_id.is_empty()
        || call_id.len() > 128
        || !call_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Ok(());
    }
    let body = json!({
        "path": plan.path,
        "formatter": plan.formatter,
        "argv": plan.argv,
        "cwd": plan.cwd,
    });
    let path = plans_dir(engine_home).join(format!("{call_id}.json"));
    let _ = std::fs::remove_file(&path);
    std::fs::write(path, serde_json::to_vec(&body).unwrap_or_default())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn plan(trust: Trust) -> FormatterPlan {
        FormatterPlan {
            path: "/w/a.ts".into(),
            formatter: "biome",
            argv: vec!["biome".into(), "format".into()],
            cwd: "/w".into(),
            trust,
            fingerprint: None,
            check_id: None,
            because: Vec::new(),
        }
    }

    #[test]
    fn a_project_formatter_is_planned_only_in_a_trusted_folder() {
        assert!(plannable(&plan(Trust::Toolchain), false));
        assert!(!plannable(&plan(Trust::Project), false));
        assert!(plannable(&plan(Trust::Project), true));
    }

    #[test]
    fn a_plan_is_named_by_its_call_and_nothing_else() {
        let home = tempfile::tempdir().unwrap();
        install(home.path()).unwrap();
        write_plan(home.path(), "toolu_01AB", &plan(Trust::Toolchain)).unwrap();
        write_plan(home.path(), "../escape", &plan(Trust::Toolchain)).unwrap();
        let names: Vec<String> = std::fs::read_dir(plans_dir(home.path()))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["toolu_01AB.json".to_string()]);
        assert!(script_path(home.path()).is_file());
        let line = command(Path::new("/opt/node"), home.path());
        assert!(line.starts_with("'/opt/node' '"));
    }
}
