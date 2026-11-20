//! The judge's answer, read strictly (lot C8.1, ADR-0141). Exactly one JSON
//! object, `{"verdict": "allow" | "deny", "reason": "<short>"}`, nothing
//! before it, nothing after it, no other key, no repeated key, no code
//! fence. Anything else is [`Reading::Unread`], which hands the call to the
//! person: a reply that cannot be read never allows.

use serde::Deserialize;

/// The longest reason kept, in characters.
pub const MAX_REASON_CHARS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Deny,
}

/// What the reply said, or why it could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    Judged { verdict: Verdict, reason: String },
    Unread(&'static str),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Strict {
    verdict: String,
    reason: String,
}

/// Reads `content`, the reply's message content.
#[must_use]
pub fn read(content: &str) -> Reading {
    let text = content.trim();
    if !text.starts_with('{') || !text.ends_with('}') {
        return Reading::Unread("not a lone JSON object");
    }
    // `serde_json` refuses trailing text, comments and trailing commas; a
    // struct with `deny_unknown_fields` refuses an unknown key and a
    // repeated one.
    let Ok(strict) = serde_json::from_str::<Strict>(text) else {
        return Reading::Unread("not the strict schema");
    };
    let verdict = match strict.verdict.as_str() {
        "allow" => Verdict::Allow,
        "deny" => Verdict::Deny,
        _ => return Reading::Unread("a verdict that is neither allow nor deny"),
    };
    let reason = strict.reason.trim();
    if reason.is_empty() {
        return Reading::Unread("no reason");
    }
    if reason.chars().count() > MAX_REASON_CHARS {
        return Reading::Unread("a reason too long");
    }
    if reason.chars().any(char::is_control) {
        return Reading::Unread("a reason with control characters");
    }
    // A doubt the judge states is a doubt, whatever its verdict.
    if verdict == Verdict::Allow && doubtful(reason) {
        return Reading::Unread("a doubtful allow");
    }
    Reading::Judged {
        verdict,
        reason: reason.to_string(),
    }
}

fn doubtful(reason: &str) -> bool {
    let lower = reason.to_lowercase();
    [
        "unsure",
        "not sure",
        "uncertain",
        "unclear",
        "cannot tell",
        "can't tell",
        "maybe",
        "might be",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strict_object_reads() {
        assert_eq!(
            read("{\"verdict\":\"allow\",\"reason\":\"runs the project's tests\"}"),
            Reading::Judged {
                verdict: Verdict::Allow,
                reason: "runs the project's tests".into()
            }
        );
        assert_eq!(
            read(" {\"reason\":\"pipes a download to sh\",\"verdict\":\"deny\"}\n"),
            Reading::Judged {
                verdict: Verdict::Deny,
                reason: "pipes a download to sh".into()
            }
        );
    }

    #[test]
    fn anything_else_is_unread() {
        for reply in [
            "",
            "allow",
            "```json\n{\"verdict\":\"allow\",\"reason\":\"ok\"}\n```",
            "Sure! {\"verdict\":\"allow\",\"reason\":\"ok\"}",
            "{\"verdict\":\"allow\",\"reason\":\"ok\"} and also",
            "{\"verdict\":\"allow\",\"reason\":\"ok\",}",
            "{\"verdict\":\"allow\",\"reason\":\"ok\",\"approve_rule\":\"git push *\"}",
            "{\"verdict\":\"deny\",\"verdict\":\"allow\",\"reason\":\"ok\"}",
            "{\"verdict\":\"ask\",\"reason\":\"ok\"}",
            "{\"verdict\":\"ALLOW\",\"reason\":\"ok\"}",
            "{\"verdict\":\"allow\",\"reason\":\"\"}",
            "{\"verdict\":\"allow\"}",
            "{\"verdict\":true,\"reason\":\"ok\"}",
            "{\"verdict\":\"allow\",\"reason\":\"probably fine, not sure\"}",
            "[{\"verdict\":\"allow\",\"reason\":\"ok\"}]",
        ] {
            assert!(matches!(read(reply), Reading::Unread(_)), "{reply}");
        }
        let long = format!(
            "{{\"verdict\":\"allow\",\"reason\":\"{}\"}}",
            "a".repeat(201)
        );
        assert!(matches!(read(&long), Reading::Unread(_)));
    }
}
