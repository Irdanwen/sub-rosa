//! A base that collects nothing in the clean tree, and the files git ignores at the run's start (passes 6 and 7).
//! A part of [`super`] (`clean.rs`), apart for its size.

use super::*;

/// Why the base's pytest collects nothing in the clean tree while the
/// working folder's would (passes 6 and 7): no test ran, pytest did not end
/// as a run (0) or as "no test collected" (5), and the module its error
/// misses is a file git IGNORED at the run's start (step 0), present then
/// with its print kept in the opening, and the same now in the working
/// folder. A file the run created or changed is never the excuse, and the
/// answer does not depend on when the first verdict was taken. The error's
/// line and that file.
pub(super) fn base_collects_nothing(
    ran: &Ran,
    tree: &Path,
    opening: &super::super::lock::Opening,
) -> Option<String> {
    if !ran.report.ran.is_empty() || matches!(ran.exit, Some(0 | 5)) {
        return None;
    }
    let error = ran
        .output
        .lines()
        .map(str::trim)
        .map(|line| line.trim_start_matches("E ").trim())
        .find(|line| line.contains("Error:") || line.starts_with("ERROR"))
        .unwrap_or("no test collected")
        .to_string();
    let module = error
        .split("No module named '")
        .nth(1)
        .and_then(|rest| rest.split('\'').next())
        .map(|name| name.replace('.', "/"));
    let file = module.and_then(|path| {
        [
            format!("{path}.py"),
            format!("src/{path}.py"),
            format!("{path}/__init__.py"),
            format!("src/{path}/__init__.py"),
        ]
        .into_iter()
        .find(|candidate| {
            let Some(at_start) = opening.ignored.get(candidate) else {
                return false;
            };
            !tree.join(candidate).exists()
                && print_of(&opening.root.join(candidate)).as_deref() == Some(at_start.as_str())
        })
    })?;
    Some(crate::tr!(
        "the base's tests cannot be collected in the clean tree ({error}): {file} is a file git ignores, there before the run and unchanged by it (generated at install time), not in the base",
        error = error,
        file = file
    ))
}

/// A file's print (sha-256), or `None` when it cannot be read.
pub(super) fn print_of(path: &Path) -> Option<String> {
    use sha2::Digest as _;
    let bytes = std::fs::read(path).ok()?;
    Some(
        sha2::Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
}

/// The Python files git ignores in `root` at the run's start, with their
/// print (pass 7): what may excuse a base that collects nothing. An ignored
/// folder is listed whole and never walked (`--directory`), and the list is
/// bounded.
#[must_use]
pub fn ignored_prints(root: &Path, data_dir: Option<&Path>) -> BTreeMap<String, String> {
    const MOST: usize = 512;
    let mut out = BTreeMap::new();
    let Some(data_dir) = data_dir else {
        return out;
    };
    let Some(view) = crate::code::repo_git::View::open(root, false, data_dir) else {
        return out;
    };
    let Ok(output) = crate::code::repo_git::output(view.command().args([
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "--",
        ".",
    ])) else {
        return out;
    };
    if !output.status.success() {
        return out;
    }
    for name in output.stdout.split(|byte| *byte == 0) {
        let name = String::from_utf8_lossy(name).into_owned();
        if !(name.ends_with(".py") || name.ends_with(".pyi")) {
            continue;
        }
        let at = root.join(&name);
        if at
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() <= 1 << 20)
        {
            if let Some(print) = print_of(&at) {
                out.insert(name, print);
            }
        }
        if out.len() >= MOST {
            break;
        }
    }
    out
}
