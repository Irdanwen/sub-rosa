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
//! ([`judge`]). Pass 6: an input out of the card's domain ([`in_domain`])
//! is no proof. A proved contestation goes back to the check author with
//! the input and both results, once, never which is the builder's; the
//! author answers with an executed check or "the card does not decide"
//! (`super::answer`). There is no label: a rival proved after that round
//! is counted, never acted on. One not proved (red on the rival, the same
//! result, a rival that does not load, a reply the app cannot read) is set
//! aside: it goes nowhere and counts only in the measure. An unreadable
//! reply is never a contestation. Pass 7: a rival with the SAME result
//! opens that one round too, the author told the input alone; a reply cut
//! at its tokens or empty is set aside ([`SetAside::Cut`]) with its cause.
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
    /// The input is out of the card's domain (pass 6): not of the types,
    /// or not of the number, the signature writes.
    OutOfDomain,
    /// The operator refused the seat's model: said, no other model asked.
    SeatRefused,
    /// The seat's reply was cut at its tokens (`finish_reason: length`),
    /// or came back empty (pass 7): said with its cause, counted, never a
    /// proof, and never asked again.
    Cut,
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
    /// The rival and its input, as the seat wrote them: what the check
    /// author's round runs again (`answer`).
    pub proposal: Option<Rival>,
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

// --- Pass 6: the seat's model, its failures, the card's domain -------------

/// The seat's model (pass 6): served by Carpe Diem on `/v1` in a TEE
/// (attested, end to end encrypted), of the deepseek family, neither the
/// check author's (kimi) nor the builder's (qwen), C7.1's rule. Chosen on a
/// sample of 15 cards against the other models served that day (ADR-0132,
/// the addendum of pass 6). One model: a refusal of it is said, never
/// answered by asking another.
pub const SEAT_MODEL: &str = "e2ee-deepseek-v4-1-flash-1017";

/// Why the seat gave no reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeatFailure {
    /// The operator refused the seat's model (gone upstream, unknown): said
    /// with its cause, no other model asked.
    ModelRefused(String),
    /// The reply was cut at its tokens (`finish_reason: length`) or came
    /// back empty (pass 7: the seat's model reasoned through its whole
    /// budget and wrote nothing). Said with its cause; no second call.
    Cut(String),
    /// Anything else: no key, the network, a status, a body not read.
    Unavailable(String),
}

/// What one reply of the seat used: its tokens, and what Carpe Diem says
/// it billed (`x-carpe-cost-usdc-micro`), when it says so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Used {
    pub prompt: u64,
    pub completion: u64,
    pub reasoning: u64,
    /// Micro-USDC, from the response's header; `None` when absent.
    pub billed_micro: Option<u64>,
    /// Pass 9 (E5): the call went out and nothing readable came back (a
    /// status of the operator's side, a connection cut, a body the app does
    /// not read): it may have been billed, and its tokens are unknown.
    #[serde(default)]
    pub lost: bool,
    /// Pass 10 (F5): the reply's usage was incomplete (a count missing, or
    /// no usage at all): its tokens are not believed, the cap counts what
    /// the sizes of the request and of the reply say at least.
    #[serde(default)]
    pub partial: bool,
    /// The characters of the request (its system prompt and its message).
    #[serde(default)]
    pub asked_chars: u64,
    /// The characters of the reply's content.
    #[serde(default)]
    pub answered_chars: u64,
}

/// Why a 200 reply holds nothing the app may read (pass 7): cut at its
/// tokens, or empty. `None`: a reply to read.
#[must_use]
pub fn cut_cause(value: &serde_json::Value) -> Option<String> {
    let choice = &value["choices"][0];
    let reasoning = value["usage"]["completion_tokens_details"]["reasoning_tokens"]
        .as_u64()
        .unwrap_or(0);
    let completion = value["usage"]["completion_tokens"].as_u64().unwrap_or(0);
    if choice["finish_reason"].as_str() == Some("length") {
        return Some(format!(
            "the seat's reply was cut at its tokens (finish_reason: length, {completion} completion tokens, {reasoning} of them reasoning)"
        ));
    }
    let content = choice["message"]["content"].as_str().unwrap_or_default();
    if content.trim().is_empty() {
        return Some(format!(
            "the seat's reply is empty ({completion} completion tokens, {reasoning} of them reasoning)"
        ));
    }
    None
}

/// Where a key and a base come from (the app's settings, or a test's).
pub type Credentials = dyn Fn() -> Option<(String, String)> + Send + Sync;

/// The objection seat on Carpe Diem: one request to `/v1/chat/completions`
/// with [`SEAT_MODEL`], [`SYSTEM`] and the message, bounded in tokens and
/// in time.
pub struct CarpeSeat {
    pub(crate) model: String,
    credentials: Box<Credentials>,
    /// What the replies used, for the caller's accounting: the tokens, and
    /// the cost Carpe Diem billed for each.
    pub(crate) used: std::sync::Mutex<Vec<Used>>,
    /// Pass 7: thinking switched off (`venice_parameters.disable_thinking`),
    /// the only reasoning bound this model honours (a cap of zero). Off in
    /// the app: the measure's own experiment on the replies that came back
    /// empty.
    pub(crate) no_thinking: bool,
}

impl CarpeSeat {
    #[must_use]
    pub fn new(credentials: Box<Credentials>) -> Self {
        Self::on(SEAT_MODEL, credentials)
    }

    /// The same seat on another model: the choice of the seat's model is
    /// measured on a sample before it is written in [`SEAT_MODEL`].
    #[must_use]
    pub(crate) fn on(model: &str, credentials: Box<Credentials>) -> Self {
        Self {
            model: model.to_string(),
            credentials,
            used: std::sync::Mutex::new(Vec::new()),
            no_thinking: false,
        }
    }
}

/// Whether a refused call refused the MODEL: a 400 or a 404 whose code is
/// `MODEL_ERROR`, or whose message says the model is gone or unknown.
#[must_use]
pub fn refused_the_model(status: u16, body: &str) -> bool {
    if !matches!(status, 400 | 404) {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("model_error")
        || lower.contains("no longer available")
        || lower.contains("unknown model")
        || lower.contains("model not found")
}

impl super::ObjectionSeat for CarpeSeat {
    fn contest(&self, message: &str) -> Result<String, SeatFailure> {
        let Some((base, key)) = (self.credentials)() else {
            return Err(SeatFailure::Unavailable("no Carpe Diem key".into()));
        };
        let root = crate::carpe_diem::settings::operator_root_of(base.trim());
        let secure = root.starts_with("https://") || root.starts_with("http://127.0.0.1:");
        if !secure {
            return Err(SeatFailure::Unavailable(
                "the operator's address is not HTTPS".into(),
            ));
        }
        let url = format!("{root}/v1/chat/completions");
        let mut body = serde_json::json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": SYSTEM},
                {"role": "user", "content": message},
            ],
            "max_tokens": 12000,
            "temperature": 0,
        });
        if self.no_thinking {
            body["venice_parameters"] = serde_json::json!({"disable_thinking": true});
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| SeatFailure::Unavailable(error.to_string()))?;
        let answered: Result<(u16, Option<u64>, String), String> = runtime.block_on(async move {
            let client = crate::http_client::credentialed(std::time::Duration::from_secs(240))
                .build()
                .map_err(|error| error.to_string())?;
            let response = client
                .post(&url)
                .bearer_auth(key)
                .json(&body)
                .send()
                .await
                .map_err(|error| error.to_string())?;
            let status = response.status().as_u16();
            let billed = response
                .headers()
                .get("x-carpe-cost-usdc-micro")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<u64>().ok());
            let text = response.text().await.map_err(|error| error.to_string())?;
            Ok((status, billed, text))
        });
        // Pass 9 (E5): a call that went out and came back unread is kept,
        // lost, for the caller's cap: it may have been billed.
        let asked_chars = (SYSTEM.len() + message.len()) as u64;
        let lost = || {
            if let Ok(mut used) = self.used.lock() {
                used.push(Used {
                    lost: true,
                    asked_chars,
                    ..Used::default()
                });
            }
        };
        let (status, billed, text) = match answered {
            Ok(answered) => answered,
            Err(cause) => {
                lost();
                return Err(SeatFailure::Unavailable(cause));
            }
        };
        if refused_the_model(status, &text) {
            return Err(SeatFailure::ModelRefused(format!(
                "Carpe Diem refused the seat's model {} ({status}): {}",
                self.model,
                text.chars().take(200).collect::<String>()
            )));
        }
        if status != 200 {
            // Pass 10 (F5): a call refused for its rate may still have been
            // billed upstream: no call is free for the cap.
            if status >= 500 || status == 429 {
                lost();
            }
            return Err(SeatFailure::Unavailable(format!("status {status}")));
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            lost();
            return Err(SeatFailure::Unavailable(
                "a body the app does not read".into(),
            ));
        };
        if let Ok(mut used) = self.used.lock() {
            used.push(Used {
                partial: value["usage"]["prompt_tokens"].as_u64().is_none()
                    || value["usage"]["completion_tokens"].as_u64().is_none(),
                asked_chars,
                answered_chars: value["choices"][0]["message"]["content"]
                    .as_str()
                    .map_or(0, |content| content.len() as u64),
                prompt: value["usage"]["prompt_tokens"].as_u64().unwrap_or(0),
                completion: value["usage"]["completion_tokens"].as_u64().unwrap_or(0),
                reasoning: value["usage"]["completion_tokens_details"]["reasoning_tokens"]
                    .as_u64()
                    .unwrap_or(0),
                billed_micro: billed,
                lost: false,
            });
        }
        // A reply cut at its tokens, or empty, proves nothing (pass 7):
        // said with its cause, never read, never asked again.
        if let Some(cause) = cut_cause(&value) {
            return Err(SeatFailure::Cut(cause));
        }
        value["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| SeatFailure::Unavailable("no content".into()))
    }
}

/// Whether `args` call `call` within the card's domain (pass 6): the
/// number of arguments the signature takes, and each argument of the type
/// the interface writes (`str`/`string`, `int`, `float`/`number`,
/// `bool`/`boolean`, a list or `T[]`, a `dict`/`object`, `None`/`null` only
/// where the type allows it). Checked by the app on the form received,
/// never by the seat. A type the app does not read constrains nothing.
pub fn in_domain(interface: &str, call: &str, args: &[serde_json::Value]) -> Result<(), String> {
    let Some(params) = signature(interface, call) else {
        return Err(format!("the card writes no signature for {call}"));
    };
    let starred = params.iter().any(|param| param.starred);
    let required = params
        .iter()
        .filter(|param| !param.starred && !param.defaulted)
        .count();
    let total = params.iter().filter(|param| !param.starred).count();
    if args.len() < required || (!starred && args.len() > total) {
        return Err(format!(
            "{call} takes {required} to {total} arguments, the input gives {}",
            args.len()
        ));
    }
    for (param, arg) in params.iter().filter(|param| !param.starred).zip(args) {
        if let Some(kind) = &param.kind {
            if !fits(kind, arg) {
                return Err(format!(
                    "{} is {kind} by the card, the input gives {}",
                    param.name,
                    super::exec::kept(&arg.to_string())
                ));
            }
        }
    }
    Ok(())
}

struct Typed {
    name: String,
    kind: Option<String>,
    defaulted: bool,
    starred: bool,
}

fn signature(interface: &str, call: &str) -> Option<Vec<Typed>> {
    let pattern = regex::Regex::new(&format!(r"\b{}\s*\(", regex::escape(call))).ok()?;
    let found = pattern.find(interface)?;
    let open = found.end() - 1;
    let close = super::vet::closing(interface, open)?;
    let inside = &interface[open + 1..close];
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    let mut parts = Vec::new();
    for c in inside.chars() {
        match c {
            '[' | '(' | '{' | '<' => depth += 1,
            ']' | ')' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(c);
    }
    parts.push(current);
    for part in parts {
        let part = part.trim();
        if part.is_empty() || matches!(part, "self" | "&self" | "/" | "*") {
            continue;
        }
        let starred = part.starts_with('*') || part.starts_with("...");
        let (head, defaulted) = match part.split_once('=') {
            Some((head, _)) => (head, true),
            None => (part, part.ends_with('?')),
        };
        let (name, kind) = match head.split_once(':') {
            Some((name, kind)) => (name.trim(), Some(kind.trim().to_string())),
            None => (head.trim(), None),
        };
        out.push(Typed {
            name: name
                .trim_start_matches(['*', '.'])
                .trim_end_matches('?')
                .to_string(),
            kind: kind.filter(|kind| !kind.is_empty()),
            defaulted,
            starred,
        });
    }
    Some(out)
}

/// Whether `value` fits the written type `kind`.
fn fits(kind: &str, value: &serde_json::Value) -> bool {
    use serde_json::Value;
    let kind = kind.trim();
    // A union: any branch.
    if kind.contains('|') {
        return kind.split('|').any(|branch| fits(branch, value));
    }
    if let Some(inner) = kind
        .strip_prefix("Optional[")
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return value.is_null() || fits(inner, value);
    }
    let element = |inner: &str| -> bool {
        value
            .as_array()
            .is_some_and(|items| items.iter().all(|item| fits(inner, item)))
    };
    if let Some(inner) = kind.strip_suffix("[]") {
        return element(inner);
    }
    for prefix in ["list[", "List[", "Sequence[", "Array<"] {
        if let Some(inner) = kind.strip_prefix(prefix) {
            return element(inner.trim_end_matches([']', '>']));
        }
    }
    match kind {
        "str" | "string" | "&str" | "String" => matches!(value, Value::String(_)),
        "int" | "usize" | "i64" | "u64" | "i32" | "u32" => value.is_i64() || value.is_u64(),
        "float" | "number" | "f64" | "f32" => value.is_number(),
        "bool" | "boolean" => value.is_boolean(),
        "list" | "tuple" | "Array" => value.is_array(),
        "dict" | "object" | "Record<string, unknown>" => value.is_object(),
        "None" | "null" | "undefined" => value.is_null(),
        _ => true,
    }
}
