//! The person's gesture in the command line (lot C8.1, pass 3): a card
//! the policy would refuse is asked of the person on their terminal
//! (`y/N`), and refused without one; a card whose command matches a
//! pattern the person typed at the launch (`--allow`) is allowed once.
//!
//! The terminal is the person's only when the CLI's own standard input and
//! error are terminals: a run started by a script, a bench or a service
//! (stdin from `/dev/null`, a pipe) never prompts, and refuses. The answer
//! is read from `/dev/tty`, never from the run's standard input (which may
//! carry the prompt, `--prompt-file -`).

use crate::code::event::ApprovalDecision;

use super::args::ApprovalPolicy;

/// Where the person may answer.
pub trait Terminal {
    /// The person's answer to `question`, `None` when there is no one to
    /// ask (no terminal).
    fn ask(&self, question: &str) -> Option<bool>;
}

/// The CLI's own terminal, when it has one.
pub struct Tty;

/// Whether the descriptors `fds` are all terminals.
#[must_use]
pub fn terminals(fds: &[i32]) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: isatty(3) on descriptors of this process, read only.
        !fds.is_empty() && fds.iter().all(|fd| unsafe { libc::isatty(*fd) } == 1)
    }
    #[cfg(not(unix))]
    {
        let _ = fds;
        false
    }
}

impl Terminal for Tty {
    fn ask(&self, question: &str) -> Option<bool> {
        if !terminals(&[0, 2]) {
            return None;
        }
        use std::io::{BufRead as _, Write as _};
        let tty = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .ok()?;
        let mut writer = tty.try_clone().ok()?;
        writeln!(writer).ok()?;
        write!(writer, "{question} [y/N] ").ok()?;
        writer.flush().ok()?;
        let mut line = String::new();
        std::io::BufReader::new(tty).read_line(&mut line).ok()?;
        Some(matches!(
            line.trim().to_lowercase().as_str(),
            "y" | "yes" | "o" | "oui"
        ))
    }
}

/// Whether `subject` matches `pattern`, `*` standing for any text (and
/// nothing else special).
#[must_use]
pub fn matches(pattern: &str, subject: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == subject;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !subject.starts_with(first) || subject.len() < first.len() + last.len() {
        return false;
    }
    let mut rest = &subject[first.len()..];
    for middle in &parts[1..parts.len() - 1] {
        match rest.find(middle) {
            Some(at) => rest = &rest[at + middle.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

/// The decision for a card: the policy's when it allows, else a pattern
/// the person typed at the launch, else the person's answer on their
/// terminal; refused when there is none.
#[must_use]
pub fn decide(
    policy: ApprovalPolicy,
    rule: Option<&str>,
    subject: &str,
    allow: &[String],
    terminal: &dyn Terminal,
) -> ApprovalDecision {
    if policy.decide(rule) == ApprovalDecision::Once {
        return ApprovalDecision::Once;
    }
    if !subject.is_empty() && allow.iter().any(|pattern| matches(pattern, subject)) {
        return ApprovalDecision::Once;
    }
    let shown: String = subject.chars().take(400).collect();
    match terminal.ask(&crate::tr!(
        "Sub Rosa asks you: run this? {command}",
        command = shown
    )) {
        Some(true) => ApprovalDecision::Once,
        Some(false) | None => ApprovalDecision::Deny,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Answers(Option<bool>);
    impl Terminal for Answers {
        fn ask(&self, _question: &str) -> Option<bool> {
            self.0
        }
    }

    #[test]
    fn a_card_is_the_persons_on_a_terminal_and_refused_without_one() {
        let rule = Some("plugin_rule:subrosa_rule:abc");
        let deny = ApprovalPolicy::Deny;
        assert_eq!(
            decide(deny, rule, "python -c 'x'", &[], &Answers(None)),
            ApprovalDecision::Deny
        );
        assert_eq!(
            decide(deny, rule, "python -c 'x'", &[], &Answers(Some(false))),
            ApprovalDecision::Deny
        );
        assert_eq!(
            decide(deny, rule, "python -c 'x'", &[], &Answers(Some(true))),
            ApprovalDecision::Once
        );
        let allow = vec!["python -c *".to_string()];
        assert_eq!(
            decide(deny, rule, "python -c 'x'", &allow, &Answers(None)),
            ApprovalDecision::Once
        );
        assert_eq!(
            decide(deny, rule, "python3 -c 'x'", &allow, &Answers(None)),
            ApprovalDecision::Deny
        );
        // A policy that allows stays as it was.
        assert_eq!(
            decide(ApprovalPolicy::Once, rule, "", &[], &Answers(None)),
            ApprovalDecision::Once
        );
    }

    /// The CLI's own terminal is the person's only when its standard input
    /// and error are terminals: here a pipe made by the test is not one.
    #[test]
    fn a_pipe_is_no_terminal() {
        let mut fds = [0i32; 2];
        // SAFETY: pipe(2) into an array of two descriptors, closed below.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        assert!(!terminals(&fds));
        assert!(!terminals(&[]));
        // SAFETY: the test's own descriptors.
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
        // Under the gate (stdin from /dev/null) the CLI's own is none either.
        if !terminals(&[0]) {
            assert_eq!(Tty.ask("x"), None);
        }
    }

    #[test]
    fn a_pattern_matches_with_stars_and_nothing_else() {
        assert!(matches("python -c *", "python -c 'print(1)'"));
        assert!(matches("*pytest*", "uv run pytest -q"));
        assert!(matches("make test", "make test"));
        assert!(!matches("make test", "make test; rm -rf ."));
        assert!(!matches("python -c *", "python3 -c x"));
        assert!(matches("a*b*c", "a1b2c"));
        assert!(!matches("a*b*c", "a1c2b"));
    }
}
