//! What "this session" holds on a rule's approval card (ADR-0126, third and
//! fourth addenda), in this process only.
//!
//! The runtime is never told "session" nor "always" for a rule's card: its
//! own memory keys an answer by text, so an edited rule would not mean what
//! the person left on the card, and a computed word would be allowed again
//! under the same text. The app tells the runtime "once" and keeps the
//! answer here instead:
//!
//! - a card that proposes rules keeps them, as the person edited them, for
//!   the session that asked (and its children);
//! - a card that proposes none keeps its exact key (tool, project, folder,
//!   text) with the reasons the card showed: the same request is allowed
//!   again only for those reasons, never for a reason the person did not
//!   see, and never for a path out of the project, a path that cannot be
//!   resolved or a changed environment (those are asked each time).
//!
//! Every card carries an identifier of its own, used once: the app answers
//! with it, and the answer goes to the session that asked, never to
//! another one that asked the same thing.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use super::{check, Kept, Rule, Source, Written};

/// The cards the service asked, newest last.
const MAX_ISSUED: usize = 512;
/// The rules one session may hold.
const MAX_SESSION_RULES: usize = 200;

/// Reasons an exact key never lifts: they depend on the disk or the
/// terminal at the time of the request, not on its text.
pub const NEVER_LIFTED: &[&str] = &[
    "env_changed",
    "env_unknown",
    "external_directory",
    "unresolved_path",
    // A secret file's content goes to the model again each time, and the
    // file may have changed: asked every time (lot C3.5).
    "secret_read",
    "secret_tree_unknown",
    // A read that may reach a secret, or one the kernel refuses: asked (or
    // refused) every time too.
    "secret_possible",
    "secret_unknown",
    "secret_kernel",
    "session_store",
];

/// A reason as the card showed it.
pub type Shown = (String, String);

#[derive(Clone)]
struct Issued {
    card: String,
    key: String,
    session: String,
    keepable: bool,
    exact_reusable: bool,
    reasons: Vec<Shown>,
}

#[derive(Default)]
struct Held {
    issued: VecDeque<Issued>,
    rules: HashMap<String, Vec<Rule>>,
    /// By session, the exact keys held and the reasons each card showed.
    exact: HashMap<String, HashMap<String, Vec<Shown>>>,
}

static HELD: LazyLock<Mutex<Held>> = LazyLock::new(|| Mutex::new(Held::default()));

/// A card as the service issued it (lot C8.7): its session, its JSON and
/// how long the command it judged is in full.
struct ShownCard {
    card: String,
    session: String,
    body: serde_json::Value,
    full_chars: usize,
    at: std::time::Instant,
}

/// How long a card the service issued may be shown: the runtime asks right
/// after the question, and refuses by itself at 60 s. Older, it is gone.
pub const CARD_TTL: std::time::Duration = std::time::Duration::from_secs(120);

/// The cards issued, newest last, bounded as `issued`.
static SHOWN: LazyLock<Mutex<VecDeque<ShownCard>>> = LazyLock::new(|| Mutex::new(VecDeque::new()));

/// Keeps the card `card` the service just issued to `session`, as it is.
pub fn remember_shown(card: &str, session: &str, body: &serde_json::Value, full_chars: usize) {
    remember_shown_at(card, session, body, full_chars, std::time::Instant::now());
}

/// [`remember_shown`], issued at `at` (tests: a card issued long ago).
pub fn remember_shown_at(
    card: &str,
    session: &str,
    body: &serde_json::Value,
    full_chars: usize,
    at: std::time::Instant,
) {
    if session.is_empty() {
        return;
    }
    let mut shown = SHOWN.lock().unwrap_or_else(PoisonError::into_inner);
    shown.push_back(ShownCard {
        card: card.to_string(),
        session: session.to_string(),
        body: body.clone(),
        full_chars,
        at,
    });
    while shown.len() > MAX_ISSUED {
        shown.pop_front();
    }
}

/// The card `card` the service issued to `session`, taken once: its JSON
/// and its command's full length in characters. `None` for a card it did
/// not issue to that session, one already taken, or one older than
/// [`CARD_TTL`].
#[must_use]
pub fn take_shown(card: &str, session: &str) -> Option<(serde_json::Value, usize)> {
    let mut shown = SHOWN.lock().unwrap_or_else(PoisonError::into_inner);
    shown.retain(|kept| kept.at.elapsed() < CARD_TTL);
    let at = shown
        .iter()
        .position(|kept| kept.card == card && kept.session == session)?;
    shown.remove(at).map(|kept| (kept.body, kept.full_chars))
}

fn held() -> MutexGuard<'static, Held> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a card showing `reasons` may offer "this session" for its exact
/// key.
#[must_use]
pub fn exact_may_be_held(reasons: &[Shown]) -> bool {
    !reasons
        .iter()
        .any(|(code, _)| NEVER_LIFTED.contains(&code.as_str()))
}

/// The service asked `session` about a card; returns the card's own
/// identifier, which the app gives back with the answer.
#[must_use]
pub fn issued(
    key: &str,
    session: &str,
    keepable: bool,
    exact_reusable: bool,
    reasons: Vec<Shown>,
) -> String {
    let card = uuid::Uuid::new_v4().simple().to_string();
    if session.is_empty() {
        return card;
    }
    let mut held = held();
    held.issued.push_back(Issued {
        card: card.clone(),
        key: key.to_string(),
        session: session.to_string(),
        keepable,
        exact_reusable,
        reasons,
    });
    while held.issued.len() > MAX_ISSUED {
        held.issued.pop_front();
    }
    card
}

/// The person answered "this session" on the card `card`: its rules, as
/// edited, or its exact request with the reasons it showed. The card is
/// used once. A rule that no longer matches the request it answers is
/// refused, and nothing is kept.
pub fn keep(
    card: &str,
    kept: &[Kept],
    _by: &crate::code::auto::authority::PersonGesture,
) -> Result<usize, String> {
    let mut held = held();
    let Some(at) = held.issued.iter().position(|issued| issued.card == card) else {
        return Err("no card of this process has this identifier".to_string());
    };
    let Some(asked) = held.issued.remove(at) else {
        return Err("no card of this process has this identifier".to_string());
    };
    if asked.keepable {
        if kept.is_empty() {
            return Err("this card keeps rules, and none was sent".to_string());
        }
        let mut rules = Vec::with_capacity(kept.len());
        for rule in kept {
            if !["terminal", "external_directory", "execute_code", "process"]
                .contains(&rule.tool.as_str())
            {
                return Err(format!(
                    "the rule {} is not one an approval keeps",
                    rule.tool
                ));
            }
            rules.push(check(
                &Written {
                    tool: rule.tool.clone(),
                    pattern: rule.pattern.trim().to_string(),
                    action: "allow".to_string(),
                    sandboxed: false,
                    matches: vec![rule.subject.clone()],
                    not_match: Vec::new(),
                    justification: None,
                },
                Source::Person,
            )?);
        }
        let held_rules = held.rules.entry(asked.session).or_default();
        if held_rules.len() + rules.len() > MAX_SESSION_RULES {
            return Err(format!(
                "this session already holds {MAX_SESSION_RULES} rules"
            ));
        }
        let count = rules.len();
        held_rules.extend(rules);
        return Ok(count);
    }
    if !asked.exact_reusable || !exact_may_be_held(&asked.reasons) {
        return Err("this request cannot be held for the session".to_string());
    }
    held.exact
        .entry(asked.session)
        .or_default()
        .insert(asked.key, asked.reasons);
    Ok(1)
}

/// The rules "this session" kept for `sessions` (a session and its
/// parents), oldest first.
#[must_use]
pub fn rules_for(sessions: &[&str]) -> Vec<Rule> {
    let held = held();
    sessions
        .iter()
        .rev()
        .filter_map(|session| held.rules.get(*session))
        .flatten()
        .cloned()
        .collect()
}

/// Whether "this session" holds the exact request `key` for `sessions`,
/// for every reason it raises now: each among those the card showed, none
/// of the reasons an exact key never lifts.
#[must_use]
pub fn holds_exact(sessions: &[&str], key: &str, now: &[Shown]) -> bool {
    if !exact_may_be_held(now) {
        return false;
    }
    let held = held();
    sessions.iter().any(|session| {
        held.exact
            .get(*session)
            .and_then(|keys| keys.get(key))
            .is_some_and(|shown| now.iter().all(|reason| shown.contains(reason)))
    })
}
