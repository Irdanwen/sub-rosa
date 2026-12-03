//! What a turn is told, and how its reply is read.
//!
//! Every prompt of the team starts with the same bytes, the repository
//! brief ([`head`]): different families share no prompt cache, but a role
//! that is asked twice, and a family that is reused, read the repository
//! once. The role's block and the card come after it.
//!
//! The builder is told the adopted checks, as text, to read: the store that
//! holds them is closed to its jail, and nothing it is given here is a path
//! it could write. The plan: "le codeur peut les lire, mais il ne les
//! possède pas".

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::Phase;
use crate::code::team::cards::Card;

/// The longest brief the loop keeps.
pub const MAX_BRIEF_BYTES: usize = 16 * 1024;
/// The most of the checks' text a builder prompt carries.
pub const MAX_CHECKS_BYTES: usize = 64 * 1024;
/// The most of a failing output a reprise carries.
pub const MAX_FAILURE_BYTES: usize = 8 * 1024;

/// The head every prompt of a loop starts with.
#[must_use]
pub fn head(brief: &str) -> String {
    format!("# Repository brief\n{brief}\n# End of the repository brief\n\n")
}

/// A turn the window is asked to make: the event the loop emits, and what
/// a restart emits again for a reprise.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnRequest {
    pub line_id: String,
    pub mandate_id: String,
    pub task_id: String,
    pub phase: Phase,
    pub role: String,
    pub model: String,
    pub attempt: i64,
    pub turn: i64,
    /// The builder's session kept from the last task, when there is one.
    pub session: Option<String>,
    pub tree: String,
    /// The role's block and the card, after the brief.
    pub prompt: String,
    /// The most the call may cost, held on the role and the card.
    pub reserved_usd: f64,
}

/// What the window reports when a turn ends.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnReport {
    pub line_id: String,
    /// The reply, `None` when the turn failed before one.
    pub reply: Option<String>,
    pub session: Option<String>,
    pub cost_usd: Option<f64>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub error: Option<String>,
    /// The turn never started (C7.6, pass 3, D1): its place was taken
    /// between the check and the call, or it was refused before it went.
    /// Nothing ran and nothing was billed, and `error` says why. The loop
    /// keeps the line and hands the same turn again, which is not a silence
    /// of the role: no attempt is spent, nothing is counted, and the
    /// builder's session is kept. A report that does not say it (a window
    /// of an older build) reads as before.
    #[serde(default)]
    pub not_started: bool,
}

fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The card, as every role is told it: the request word for word, the log,
/// then the lead's cut.
fn card_text(card: &Card) -> String {
    let mut text = format!(
        "## The person's request, word for word\n{}\n\n## Task {}: {}\n{}\n",
        card.request,
        card.position + 1,
        card.title,
        card.objective
    );
    if !card.interface.is_empty() {
        text.push_str(&format!("\n### Interface expected\n{}\n", card.interface));
    }
    text.push_str(&format!("\n### Check kind\n{}\n", card.check_kind));
    if !card.scope.is_empty() {
        text.push_str(&format!(
            "\n### Principal scope (not exclusive)\n{}\n",
            card.scope.join("\n")
        ));
    }
    if !card.log.is_empty() {
        text.push_str("\n### Questions and answers so far\n");
        for entry in &card.log {
            text.push_str(&format!(
                "{} ({}): {}\n",
                entry.kind, entry.author, entry.text
            ));
        }
    }
    text
}

/// The check author's prompt.
#[must_use]
pub fn author_prompt(brief: &str, block: &str, card: &Card) -> String {
    format!(
        "{}{block}\n\n{}\nWrite the checks of this task and end your reply with one fenced block tagged subrosa-checks. Write nothing in the project.\n",
        head(brief),
        card_text(card)
    )
}

/// The builder's prompt: the card, the adopted checks to read, and, on a
/// reprise, the failing output exactly.
#[must_use]
pub fn builder_prompt(
    brief: &str,
    block: &str,
    card: &Card,
    checks: &[(String, String)],
    failing: Option<&str>,
) -> String {
    let mut text = format!("{}{block}\n\n{}", head(brief), card_text(card));
    if !checks.is_empty() {
        text.push_str("\n## Adopted checks (read only: the app runs them, you cannot change them, and a diff that touches them fails the task)\n");
        let mut left = MAX_CHECKS_BYTES;
        for (path, body) in checks {
            let body = cut(body, left);
            left -= body.len();
            text.push_str(&format!("\n### {path}\n```\n{body}\n```\n"));
            if left == 0 {
                break;
            }
        }
    }
    if let Some(failing) = failing {
        text.push_str(&format!(
            "\n## The last control failed. Its exact output\n```\n{}\n```\nFix the code, never the checks.\n",
            cut(failing, MAX_FAILURE_BYTES)
        ));
    }
    text.push_str("\nEnd with a fenced block tagged subrosa-handoff holding {\"done\": [...], \"notDone\": [...], \"risks\": [...], \"files\": [...]}, or, to ask something, end your reply on one line that is the question.\n");
    text
}

/// What a builder's reply is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuilderReply {
    Handoff(serde_json::Value),
    Question(String),
    Silent,
}

/// Reads a builder's reply: one `subrosa-handoff` block holding an object
/// with the four lists, or a last line that is a question. Anything else
/// gave nothing readable.
#[must_use]
pub fn read_builder(reply: &str) -> BuilderReply {
    let opening = "```subrosa-handoff";
    let blocks: Vec<&str> = reply
        .split(opening)
        .skip(1)
        .filter_map(|rest| rest.split("```").next())
        .collect();
    if let [block] = blocks.as_slice() {
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(block.trim()) {
            let lists = ["done", "notDone", "risks", "files"];
            let ok = map.len() == lists.len()
                && lists
                    .iter()
                    .all(|key| map.get(*key).is_some_and(serde_json::Value::is_array));
            if ok {
                return BuilderReply::Handoff(serde_json::Value::Object(map));
            }
        }
        return BuilderReply::Silent;
    }
    if !blocks.is_empty() {
        return BuilderReply::Silent;
    }
    match reply.lines().rev().find(|line| !line.trim().is_empty()) {
        Some(last) if last.trim_end().ends_with('?') && last.trim().len() > 1 => {
            BuilderReply::Question(last.trim().to_string())
        }
        _ => BuilderReply::Silent,
    }
}

/// The repository brief of `folder`: what the loop tells every role first.
/// The names at the top of the folder (a secret-shaped name is named, never
/// read), then the head of the project's own instructions. Sorted and
/// bounded, so two roles asked at two moments read the same bytes.
#[must_use]
pub fn brief_of(folder: &Path) -> String {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| !name.starts_with('.') || name == ".github")
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names.truncate(60);
    let mut brief = format!("Folder entries:\n{}\n", names.join("\n"));
    for file in ["AGENTS.md", "CLAUDE.md", "README.md"] {
        let path = folder.join(file);
        let plain = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
        if !plain || crate::council::capture::shaped_like_a_secret(file) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&path) {
            brief.push_str(&format!("\n## {file} (head)\n{}\n", cut(&text, 3000)));
        }
    }
    cut(&brief, MAX_BRIEF_BYTES).to_string()
}
