//! What "this session" holds on a rule's approval card (ADR-0126, third
//! addendum), in this process only.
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
//!   text), only when every word of the request was known when it was
//!   judged.
//!
//! The session is the one the service saw ask, found by the card's key: the
//! app never names a runtime session.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use super::{check, Kept, Rule, Source, Written};

/// The cards the service asked, newest last.
const MAX_ISSUED: usize = 512;
/// The rules one session may hold.
const MAX_SESSION_RULES: usize = 200;

#[derive(Clone)]
struct Issued {
    key: String,
    session: String,
    keepable: bool,
    exact_reusable: bool,
}

#[derive(Default)]
struct Held {
    issued: VecDeque<Issued>,
    rules: HashMap<String, Vec<Rule>>,
    exact: HashMap<String, HashSet<String>>,
}

static HELD: LazyLock<Mutex<Held>> = LazyLock::new(|| Mutex::new(Held::default()));

fn held() -> MutexGuard<'static, Held> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The service asked `session` about a card keyed `key`.
pub fn issued(key: &str, session: &str, keepable: bool, exact_reusable: bool) {
    if session.is_empty() {
        return;
    }
    let mut held = held();
    held.issued
        .retain(|issued| issued.key != key || issued.session != session);
    held.issued.push_back(Issued {
        key: key.to_string(),
        session: session.to_string(),
        keepable,
        exact_reusable,
    });
    while held.issued.len() > MAX_ISSUED {
        held.issued.pop_front();
    }
}

/// The person answered "this session" on the card keyed `key`: its rules,
/// as edited, or its exact request. A rule that no longer matches the
/// request it answers is refused, and nothing is kept.
pub fn keep(key: &str, kept: &[Kept]) -> Result<usize, String> {
    let mut held = held();
    let Some(asked) = held
        .issued
        .iter()
        .rev()
        .find(|issued| issued.key == key)
        .cloned()
    else {
        return Err("no card of this process has this key".to_string());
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
    if !asked.exact_reusable {
        return Err("this request has a word known only when it runs".to_string());
    }
    held.exact
        .entry(asked.session)
        .or_default()
        .insert(asked.key);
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

/// Whether "this session" holds the exact request `key` for `sessions`.
#[must_use]
pub fn holds_exact(sessions: &[&str], key: &str) -> bool {
    let held = held();
    sessions.iter().any(|session| {
        held.exact
            .get(*session)
            .is_some_and(|keys| keys.contains(key))
    })
}
