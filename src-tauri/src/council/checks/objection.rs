//! The objection seat on a batch of checks (lot C7.3): it contests checks
//! too easy to satisfy. A council seat (the app's own completion, ADR-0034),
//! on another family than the check author's (C7.1's constraint).
//!
//! Pass 5 (the pilot's decision): a contestation is a PROOF the app runs,
//! never an opinion. Pass 4 measured a seat that gave its word: it contested
//! 53 real checks of 53 and every falsified one, and so told nothing. Now
//! the seat writes a RIVAL implementation of the card's module, under the
//! card's interface, and ONE input it names ([`Rival`]). The app runs the
//! adopted checks against the rival, by the same runner under the same
//! jails, as a stub; then calls the input on the rival and on the builder's
//! code, in the project's own process. The contestation is PROVED only if
//! (a) every check passes on the rival and (b) the two give different
//! results on the input (a value, or an exception by its name): the checks
//! then admit two behaviours for that input, a fact and not a judgement
//! ([`judge`]). A proved contestation goes back to the check author with
//! the input and both results, once; after that, a new one proved labels
//! the card "the checks accept two behaviours for <input>". One not proved
//! (red on the rival, the same result, a rival that does not load, a reply
//! the app cannot read) is set aside: it goes nowhere and counts only in
//! the measure. An unreadable reply is never a contestation.
//!
//! The seat sees the card's interface and the checks' text: never what the
//! checks printed, never the builder's code beyond the interface. It must
//! find the hole itself. One try per card, bounded.

use serde::Deserialize;

use super::Proposal;

/// The seat's block: where to call, which input.
pub const FENCE: &str = "subrosa-rival";
/// The seat's module, in a block of its own: code is never escaped into
/// JSON (the pass-5 measure: a rival inside a JSON string came back cut or
/// broken in most replies).
pub const MODULE_FENCE: &str = "subrosa-module";

/// What the seat is asked: its system prompt. The card and the checks
/// follow in the user message ([`rival_message`]).
pub const SYSTEM: &str = "You are the objection seat of a Sub Rosa team. You read the checks another model wrote for a task card. Your job is to PROVE they are too weak, by writing a rival implementation of the card's module that passes every one of these checks but behaves differently from what the card asks on one input you name. Sub Rosa will run the checks against your rival and call your input on your rival and on the builder's implementation (which you never see): your contestation stands only if every check passes on your rival AND the two give different results on that input. If the checks leave no such room, say so. Write ordinary code in the module's language, the whole module, exporting the card's names with their signatures. No network, no files, no clock, no randomness. Reply with two fenced blocks and nothing else, no explanation: first a block tagged subrosa-module holding the whole module, then a block tagged subrosa-rival holding one line of JSON {\"path\": <the module's path>, \"call\": <one function the card names>, \"args\": [<JSON values>]}. If the checks leave no room, reply only with a block tagged subrosa-rival holding {\"none\": <a few words>}.";

/// The most bytes a rival module may hold.
pub const MAX_RIVAL_BYTES: usize = 64 * 1024;

/// What the seat proposed: a rival module and one input.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Rival {
    pub path: String,
    pub content: String,
    /// The function of the card the input calls.
    pub call: String,
    /// Its arguments, as JSON.
    pub args: Vec<serde_json::Value>,
    pub why: String,
}

/// What the seat's reply says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// A rival to run.
    Rival(Rival),
    /// The seat found no room in the checks.
    None,
    /// No reply, or no single readable block: set aside, never a
    /// contestation.
    Unread(String),
}

#[derive(Deserialize)]
struct WireRival {
    path: String,
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
struct WireInput {
    call: String,
    #[serde(default)]
    args: Vec<serde_json::Value>,
}

/// The block, in either form: `{path, call, args}` (the module in its own
/// block), or the first form's `{rival: {path, content}, input: {call,
/// args}}`.
#[derive(Deserialize)]
struct Wire {
    rival: Option<WireRival>,
    input: Option<WireInput>,
    path: Option<String>,
    call: Option<String>,
    #[serde(default)]
    args: Vec<serde_json::Value>,
    #[serde(default)]
    why: String,
    none: Option<serde_json::Value>,
}

/// The user message of the seat: the card's interface, the module the
/// rival replaces, the checks (each file fenced). Nothing the checks
/// printed and nothing of the builder's code: the seat must find the hole
/// in the checks themselves.
#[must_use]
pub fn rival_message(interface: &str, modules: &[String], proposal: &Proposal) -> String {
    let mut out = format!(
        "The card's interface:\n{interface}\n\nThe module your rival replaces: {}\n\nThe checks ({}):\n",
        if modules.is_empty() {
            "the one the interface names".to_string()
        } else {
            modules.join(", ")
        },
        proposal.ecosystem.as_str()
    );
    for file in &proposal.files {
        out.push_str(&format!("\n--- {} ---\n{}\n", file.path, file.content));
    }
    out
}

/// The fenced blocks of `reply` tagged `tag`, each whole.
fn blocks(reply: &str, tag: &str) -> (Vec<String>, bool) {
    let mut found = Vec::new();
    let mut open: Option<Vec<&str>> = None;
    for line in reply.lines() {
        let line = line.trim_end_matches('\r');
        match open.as_mut() {
            None if line.trim() == format!("```{tag}") => open = Some(Vec::new()),
            None => {}
            Some(body) if line.trim() == "```" => {
                found.push(body.join("\n"));
                open = None;
            }
            Some(body) => body.push(line),
        }
    }
    (found, open.is_some())
}

/// What the seat's reply says; anything but one readable rival block (and,
/// in the second form, one module block) is unread. The reading may be
/// lenient on the form: a contestation is proved only by running it, so a
/// rival read wrongly can only fail to prove.
#[must_use]
pub fn read(reply: Option<&str>) -> Reply {
    let Some(reply) = reply else {
        return Reply::Unread("the objection seat did not answer".into());
    };
    let (rivals, open) = blocks(reply, FENCE);
    let [block] = rivals.as_slice() else {
        return Reply::Unread("the reply holds no single rival block".into());
    };
    if open {
        return Reply::Unread("a block is not closed".into());
    }
    let Ok(wire) = serde_json::from_str::<Wire>(block.trim()) else {
        return Reply::Unread("the rival block cannot be read".into());
    };
    if wire.none.is_some() {
        return if wire.rival.is_none() && wire.path.is_none() {
            Reply::None
        } else {
            Reply::Unread("the rival block is both a rival and none".into())
        };
    }
    let (modules, module_open) = blocks(reply, MODULE_FENCE);
    let (path, inline, call, args) = match (wire.rival, wire.input, wire.path, wire.call) {
        (Some(rival), Some(input), None, None) => {
            (rival.path, rival.content, input.call, input.args)
        }
        (None, None, Some(path), Some(call)) => (path, None, call, wire.args),
        _ => return Reply::Unread("the rival block names no module and no call".into()),
    };
    let content = match (inline, modules.as_slice(), module_open) {
        (Some(content), [], false) => content,
        (None, [module], false) => module.clone(),
        _ => return Reply::Unread("the reply holds no single module".into()),
    };
    if content.len() > MAX_RIVAL_BYTES
        || path.is_empty()
        || super::path_problem(&path).is_some()
        || call.is_empty()
    {
        return Reply::Unread("the rival or its input is out of bounds".into());
    }
    Reply::Rival(Rival {
        path,
        content,
        call,
        args,
        why: wire.why.chars().take(600).collect(),
    })
}

/// What one call gave, as the app measured it in the project's process.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum Outcome {
    /// A value, as the separation's JSON writes it.
    Value(String),
    /// An exception, by its class's name.
    Raised(String),
    /// Nothing comparable (a handle, a module that does not load, a call
    /// past its time).
    Unknown(String),
}

/// Why a contestation was not proved.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SetAside {
    Unread,
    NoRoom,
    /// The rival is not the card's module.
    NotTheModule,
    /// A check failed on the rival, or could not run on it: condition (a).
    ChecksRed,
    /// The rival and the builder's code give the same result: condition (b).
    SameResult,
    /// A result could not be compared.
    Unknown,
}

/// A contestation, judged.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Contestation {
    pub proved: bool,
    /// Why not, when it was not proved.
    pub set_aside: Option<SetAside>,
    /// The input, as a person reads it (`slugify("A--B")`).
    pub input: String,
    pub builder: Option<Outcome>,
    pub rival: Option<Outcome>,
    pub why: String,
    pub detail: String,
}

/// The judgement: proved only when every check passed on the rival (a)
/// AND the two results differ (b), both measured by the app.
#[must_use]
pub fn judge(
    checks_green_on_rival: Option<bool>,
    builder: &Outcome,
    rival: &Outcome,
) -> Option<SetAside> {
    if checks_green_on_rival != Some(true) {
        return Some(SetAside::ChecksRed);
    }
    if matches!(builder, Outcome::Unknown(_)) || matches!(rival, Outcome::Unknown(_)) {
        return Some(SetAside::Unknown);
    }
    if builder == rival {
        return Some(SetAside::SameResult);
    }
    None
}

/// The input, written as a call.
#[must_use]
pub fn input_text(rival: &Rival) -> String {
    let args: Vec<String> = rival.args.iter().map(ToString::to_string).collect();
    super::exec::kept(&format!("{}({})", rival.call, args.join(", ")))
}
