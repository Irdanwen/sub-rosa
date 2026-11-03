//! The path components git refuses to record, as git decides (ADR-0124,
//! addendum "everything the walk saw is in the tree or named").
//!
//! Git's `verify_path` (`read-cache.c`, git 2.50) refuses a component that
//! is `.git` in any case and, with `core.protectHFS` and `core.protectNTFS`
//! (both on by default), every other name a file system takes for `.git`:
//! `is_hfs_dotgit` (`path.c`, with `next_hfs_char` in `utf8.c`, which skips
//! the code points HFS+ ignores) and `is_ntfs_dotgit` (trailing dots and
//! spaces, the 8.3 short name `GIT~1`, an alternate data stream after `:`).
//! `update-index` drops such a path with a word on its error stream and
//! exits 0, so a file under one would be neither recorded nor named. The
//! walk takes every such component for a `.git` entry instead: never gone
//! into, named (`InsideGit`). The index is read back after every add all
//! the same (`Store::add_walked`), the guard that holds whatever git's rule.

/// The code points HFS+ ignores in a name (`next_hfs_char`, `utf8.c`): zero
/// width joiners, directional marks and the byte-order mark.
pub const HFS_IGNORED: [char; 16] = [
    '\u{200c}', '\u{200d}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}',
    '\u{202e}', '\u{206a}', '\u{206b}', '\u{206c}', '\u{206d}', '\u{206e}', '\u{206f}', '\u{feff}',
];

/// `is_hfs_dotgit`: the component, its ignored code points skipped and its
/// ASCII letters folded, is `.git`.
#[must_use]
pub fn is_hfs_dotgit(component: &str) -> bool {
    let mut rest = component.chars().filter(|ch| !HFS_IGNORED.contains(ch));
    for want in ".git".chars() {
        match rest.next() {
            Some(ch) if ch.is_ascii() && ch.to_ascii_lowercase() == want => {}
            _ => return false,
        }
    }
    rest.next().is_none()
}

/// `is_ntfs_dotgit`: up to the first `\` or `:`, the component is `.git`
/// or `git~1` (any case) followed only by spaces and dots.
#[must_use]
pub fn is_ntfs_dotgit(component: &str) -> bool {
    let end = component.find(['\\', ':']).unwrap_or(component.len());
    let name = &component[..end];
    let tail_ok = |skip: usize| {
        name.len() >= skip
            && name.is_char_boundary(skip)
            && name[skip..].chars().all(|ch| ch == ' ' || ch == '.')
    };
    (tail_ok(4) && name[..4].eq_ignore_ascii_case(".git"))
        || (tail_ok(5) && name[..5].eq_ignore_ascii_case("git~1"))
}

#[cfg(test)]
thread_local! {
    /// The walk knows only `.git` itself (tests only: the index's
    /// post-condition is then the guard left).
    pub(crate) static TEST_PLAIN_DOTGIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether git refuses `component` as a name on the way to a file it would
/// record: what a file system may take for `.git`.
#[must_use]
pub fn is_dotgit(component: &str) -> bool {
    #[cfg(test)]
    if TEST_PLAIN_DOTGIT.with(std::cell::Cell::get) {
        return component.eq_ignore_ascii_case(".git");
    }
    component.eq_ignore_ascii_case(".git") || is_hfs_dotgit(component) || is_ntfs_dotgit(component)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names of the audit, and others drawn from git's own rules.
    #[test]
    fn git_s_dotgit_names_are_recognised() {
        for name in [
            ".git",
            ".GIT",
            ".Git",
            "GIT~1",
            "git~1",
            ".git.",
            ".git ",
            ".git . .",
            "git~1 .",
            ".git:stream",
            "GIT~1:$DATA",
            ".g\u{200c}it",
            ".\u{200d}git",
            ".gi\u{feff}t",
            "\u{206a}.GIT",
            ".git\u{200e}",
            ".g\u{202e}i\u{206f}t",
        ] {
            assert!(is_dotgit(name), "{name:?}");
        }
        for name in [
            "git",
            ".gitx",
            ".gitignore",
            "git~2",
            ".git~1",
            "x.git",
            ".g-it",
            ".gît",
            ".git/",
            "git~1x",
            "",
        ] {
            assert!(!is_dotgit(name), "{name:?}");
        }
    }
}
