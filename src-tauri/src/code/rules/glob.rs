//! A rule's pattern (ADR-0126): `*` stands for any run of characters,
//! spaces included, `?` for one character, `\` makes the next one literal.
//! The whole subject must match. A pattern that ends in ` *` also matches
//! the subject without its last word, so `git checkout *` matches
//! `git checkout` alone (opencode's wildcard, which the arity proposals
//! are written for).

/// Whether `pattern` matches the whole of `subject`.
#[must_use]
pub fn matches(pattern: &str, subject: &str) -> bool {
    if let Some(head) = pattern.strip_suffix(" *") {
        if !head.ends_with('\\') && wild(head, subject) {
            return true;
        }
    }
    wild(pattern, subject)
}

/// Whether a shell wildcard segment (`*`, `?`, no class) matches one file
/// name, as bash reads it; the caller skips names with a leading dot.
#[must_use]
pub fn segment_matches(pattern: &str, name: &str) -> bool {
    wild(pattern, name)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Token {
    Any,
    One,
    Char(char),
}

fn tokens(pattern: &str) -> Vec<Token> {
    let mut out = Vec::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '*' => Token::Any,
            '?' => Token::One,
            '\\' => Token::Char(chars.next().unwrap_or('\\')),
            other => Token::Char(other),
        });
    }
    out
}

/// The classic two-pointer match with one backtrack point: linear in
/// practice, never exponential.
fn wild(pattern: &str, subject: &str) -> bool {
    let p = tokens(pattern);
    let s: Vec<char> = subject.chars().collect();
    let (mut pi, mut si) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while si < s.len() {
        match p.get(pi) {
            Some(Token::Any) => {
                star = Some((pi, si));
                pi += 1;
            }
            Some(Token::One) => {
                pi += 1;
                si += 1;
            }
            Some(Token::Char(c)) if *c == s[si] => {
                pi += 1;
                si += 1;
            }
            _ => match star {
                Some((sp, ss)) => {
                    pi = sp + 1;
                    si = ss + 1;
                    star = Some((sp, ss + 1));
                }
                None => return false,
            },
        }
    }
    p[pi..].iter().all(|token| *token == Token::Any)
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn a_star_spans_words_and_a_trailing_one_is_optional() {
        assert!(matches("git checkout *", "git checkout main"));
        assert!(matches("git checkout *", "git checkout"));
        assert!(!matches("git checkout *", "git checkoutx"));
        assert!(!matches("git checkout *", "git status"));
        assert!(matches("rm -*r*", "rm -rf build"));
        assert!(matches("*", ""));
        assert!(matches("a?c", "abc"));
        assert!(!matches("a?c", "ac"));
        assert!(matches(r"a\*c", "a*c"));
        assert!(!matches(r"a\*c", "abc"));
        assert!(matches("find * -delete*", "find . -name x -delete"));
        assert!(!matches("find * -delete*", "find . -name x"));
    }
}
