//! BashArity (ADR-0126, after opencode's `permission/arity.ts`): how many
//! words of a command say what it does. `git checkout main` is `git
//! checkout` doing something to `main`, so "always allow" proposes
//! `git checkout *`: neither the exact command (which would never be
//! asked again) nor `git *` (which would also allow `git push`).
//!
//! The longest known prefix of the command decides; a command the table
//! does not know counts its name alone (`ls *`).

/// Known prefixes and how many words they keep. Written from the commands a
/// code run uses; a missing entry only makes a proposal one word shorter.
const ARITY: &[(&str, usize)] = &[
    // Version control.
    ("git", 2),
    ("git config", 3),
    ("git remote", 3),
    ("git stash", 3),
    ("git worktree", 3),
    ("git submodule", 3),
    ("git lfs", 3),
    ("git bisect", 3),
    ("gh", 3),
    ("hg", 2),
    // JavaScript and TypeScript.
    ("npm", 2),
    ("npm run", 3),
    ("npm run-script", 3),
    ("npm exec", 3),
    ("pnpm", 2),
    ("pnpm run", 3),
    ("pnpm exec", 3),
    ("pnpm dlx", 3),
    ("yarn", 2),
    ("yarn run", 3),
    ("yarn workspace", 3),
    ("bun", 2),
    ("bun run", 3),
    ("bunx", 2),
    ("npx", 2),
    ("deno", 2),
    ("deno task", 3),
    ("node", 2),
    ("tsc", 1),
    // Rust, Go, Python and others.
    ("cargo", 2),
    ("rustup", 2),
    ("rustup toolchain", 3),
    ("rustup component", 3),
    ("go", 2),
    ("go mod", 3),
    ("python", 2),
    ("python3", 2),
    ("python -m", 3),
    ("python3 -m", 3),
    ("pip", 2),
    ("pip3", 2),
    ("uv", 2),
    ("uv run", 3),
    ("uv pip", 3),
    ("poetry", 2),
    ("poetry run", 3),
    ("pytest", 1),
    ("ruby", 2),
    ("bundle", 2),
    ("bundle exec", 3),
    ("swift", 2),
    ("xcodebuild", 2),
    ("mvn", 2),
    ("gradle", 2),
    ("./gradlew", 2),
    ("dotnet", 2),
    ("make", 2),
    ("cmake", 2),
    ("just", 2),
    // Containers, services, system.
    ("docker", 2),
    ("docker compose", 3),
    ("docker container", 3),
    ("docker image", 3),
    ("kubectl", 2),
    ("brew", 2),
    ("systemctl", 2),
    ("launchctl", 2),
];

fn arity_of(prefix: &str) -> Option<usize> {
    ARITY
        .iter()
        .find(|(known, _)| *known == prefix)
        .map(|(_, arity)| *arity)
}

/// The words a rule keeps for this command (the first `arity` words of the
/// longest known prefix, or the name alone), and how many of them that
/// known prefix spells out.
#[must_use]
pub fn prefix(words: &[String]) -> (&[String], usize) {
    for len in (1..=words.len()).rev() {
        if let Some(arity) = arity_of(&words[..len].join(" ")) {
            return (&words[..arity.min(words.len())], len);
        }
    }
    (&words[..words.len().min(1)], words.len().min(1))
}

/// The pattern "always allow" proposes for a command given as its words,
/// all literal: its prefix followed by ` *`, or the command itself when a
/// word of the prefix past the known one is an option, or any is computed, which a pattern
/// should not generalize over.
#[must_use]
pub fn proposal(words: &[String], literal: &[bool]) -> String {
    let (kept, known) = prefix(words);
    let exact = kept.iter().enumerate().any(|(index, word)| {
        !literal.get(index).copied().unwrap_or(false) || (index >= known && word.starts_with('-'))
    });
    if exact || kept.is_empty() {
        return escape(&words.join(" "));
    }
    format!("{} *", escape(&kept.join(" ")))
}

/// A literal made safe to read as a pattern.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '*' | '?' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_string).collect()
    }

    fn propose(text: &str) -> String {
        let w = words(text);
        let literal = vec![true; w.len()];
        proposal(&w, &literal)
    }

    #[test]
    fn always_proposes_the_meaningful_prefix() {
        assert_eq!(propose("git checkout main"), "git checkout *");
        assert_eq!(
            propose("git config --get user.name"),
            "git config --get user.name"
        );
        assert_eq!(propose("git stash pop"), "git stash pop *");
        assert_eq!(propose("npm run build -- --watch"), "npm run build *");
        assert_eq!(propose("cargo test -p x"), "cargo test *");
        assert_eq!(propose("ls -la src"), "ls *");
        assert_eq!(propose("curl https://example.com"), "curl *");
        assert_eq!(propose("python3 -m pytest tests"), "python3 -m pytest *");
        // An option where the subcommand should be: nothing to generalize.
        assert_eq!(propose("git -C sub status"), "git -C sub status");
    }

    #[test]
    fn a_computed_word_in_the_prefix_keeps_the_command_exact() {
        let w = words("git checkout $BRANCH");
        assert_eq!(proposal(&w[..2], &[true, true]), "git checkout *");
        assert_eq!(proposal(&w, &[true, false, true]), "git checkout $BRANCH");
    }

    #[test]
    fn a_literal_star_is_escaped() {
        assert_eq!(escape("echo *"), "echo \\*");
    }
}
