//! What the verdict is allowed to look at.
//!
//! A verdict with no evidence is an opinion, and an opinion about work nobody
//! read is worse than silence. So the seats are handed what actually changed
//! in the working folder, gathered here, and every seat is told to quote from
//! it.
//!
//! Two paths, and the difference is stated to the seats rather than hidden:
//!
//! - **A git repository**, which is the reliable one. The diff runs against the
//!   HEAD recorded when the agent took the mandate, so anything the session
//!   committed is visible -- a verdict that only sees the working tree would
//!   read a finished, committed job as "nothing happened". Untracked files are
//!   read separately, because `git diff` cannot see a file git has never heard
//!   of, and a newly created file is very often the whole deliverable.
//! - **A plain folder**, where the best available answer is "files touched
//!   since the sitting opened". Coarser, and inclusive by design: a file
//!   touched during the deliberation shows up. Erring wide costs some context
//!   and errs toward showing the reviewer too much, which is the right
//!   direction for a reviewer.

use std::path::Path;

/// The ceiling on what one verdict reads. A refactor across two hundred files
/// would otherwise blow the context of every seat at once and fail the whole
/// verdict rather than most of it.
const EVIDENCE_MAX_CHARS: usize = 60_000;

/// How much of one untracked or changed file is read. Enough to tell a real
/// implementation from a stub, which is the question the letter seat asks.
const FILE_MAX_CHARS: usize = 6_000;

/// How many new files are read in full. Past this the listing still names them.
const MAX_NEW_FILES: usize = 20;

/// Folders never worth reading into a prompt: they are outputs, not work.
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "__pycache__",
    "vendor",
    "Pods",
];

pub struct Evidence {
    pub text: String,
    /// `git` or `mtime`. Shown to the seats, because how the evidence was
    /// gathered changes how much weight it deserves.
    pub kind: &'static str,
    /// True when the cap bit. Never silent: a reviewer who does not know it
    /// read half the work will report on half the work as though it were all
    /// of it.
    pub truncated: bool,
}

impl Evidence {
    fn empty(kind: &'static str) -> Self {
        Self {
            text: String::new(),
            kind,
            truncated: false,
        }
    }
}

/// The cap on a reply used as evidence. Generous: a reply IS the deliverable
/// on this path, so cutting it is cutting the work itself, and the seats are
/// told when it happened.
const REPLY_MAX_CHARS: usize = 40_000;

/// What the agent said, as the thing to be judged.
///
/// Not every mandate produces files. Ask for an analysis, a rating, a rewritten
/// screenplay, and the deliverable is the reply itself -- yet the only evidence
/// this module knew how to gather was a working folder. A sitting like that
/// spent three verdict calls to write "unverifiable" once per criterion, which
/// is not a hard verdict, it is no verdict at all.
///
/// The reply is a weaker source than a diff and is labelled as such: it is
/// what the agent says it did, not what a filesystem observed. The seats are
/// told which one they are holding.
pub fn from_reply(reply: &str) -> Evidence {
    let trimmed = reply.trim();
    if trimmed.is_empty() {
        return Evidence::empty("missing");
    }
    let truncated = trimmed.chars().count() > REPLY_MAX_CHARS;
    let body: String = if truncated {
        trimmed.chars().take(REPLY_MAX_CHARS).collect()
    } else {
        trimmed.to_string()
    };
    Evidence {
        text: format!("<agent_reply>\n{body}\n</agent_reply>"),
        kind: "reply",
        truncated,
    }
}

/// Gather what changed in `working_dir`. `data_dir` is the app's data
/// folder, where a view of the repository is made (`repo_git::View`).
pub async fn gather(
    working_dir: &str,
    base_commit: Option<&str>,
    since_rfc3339: &str,
    data_dir: &Path,
) -> Evidence {
    let path = Path::new(working_dir);
    if !path.is_dir() {
        return Evidence::empty("missing");
    }
    if is_repo(working_dir).await {
        return from_git(working_dir, base_commit, data_dir).await;
    }
    from_mtime(path, since_rfc3339).await
}

/// Whether the folder is in a repository the app reads (`repo_git::locate`:
/// found by the app, never by git, and refused when its layout points
/// outside it).
async fn is_repo(working_dir: &str) -> bool {
    let folder = std::path::PathBuf::from(working_dir);
    tokio::task::spawn_blocking(move || crate::code::repo_git::locate(&folder).is_some())
        .await
        .unwrap_or(false)
}

async fn from_git(working_dir: &str, base_commit: Option<&str>, data_dir: &Path) -> Evidence {
    let mut out = String::new();
    // A recorded commit, or the view's own HEAD: never an argument that
    // could read as an option.
    let base = base_commit
        .map(str::trim)
        .filter(|value| value.len() >= 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .unwrap_or("HEAD")
        .to_string();
    // Every listing is limited to the granted folder (`-- .`, run from it),
    // all in one view.
    let Some(read) = read_in_view(working_dir, data_dir, &base).await else {
        return Evidence::empty("git");
    };
    let section = |out: &mut String, tag: &str, answer: Answer| match answer {
        Answer::Text(text) if !text.trim().is_empty() => {
            out.push_str(&format!("<{tag}>\n{}\n</{tag}>\n\n", text.trim()));
        }
        Answer::TooLarge(max) => out.push_str(&format!(
            "<{tag}>\n(larger than {} MiB, not read)\n</{tag}>\n\n",
            max / (1024 * 1024)
        )),
        _ => {}
    };
    section(&mut out, "changed_files", read.stat);
    section(&mut out, "diff", read.diff);
    if read.attributes_changed {
        out.push_str("<attributes_warning>\nThe attributes files (.gitattributes, or the repository's info/attributes) differ from the commit the work started from. Which files go through a filter was read from that commit, not from them.\n</attributes_warning>\n\n");
    }
    // A file the base routes to a filter (Git LFS, for one) is stored as
    // what the filter made of it (a pointer): never diffed, always named.
    let mut named = |tag: &str, intro: &str, names: &[String]| {
        if names.is_empty() {
            return;
        }
        out.push_str(&format!("<{tag}>\n{intro}\n"));
        for name in names {
            out.push_str(name);
            out.push('\n');
        }
        out.push_str(&format!("</{tag}>\n\n"));
    };
    named(
        "filtered_changed",
        "These files go through a filter of the repository (Git LFS, for example). They CHANGED since the work started; their content is not shown:",
        &read.filtered_changed,
    );
    named(
        "filtered_not_compared",
        "These files go through a filter of the repository that is not Git LFS; whether they changed could not be compared:",
        &read.filtered_uncompared,
    );
    named(
        "filtered_files",
        "These files go through a filter of the repository (Git LFS, for example); they are unchanged since the work started:",
        &read.filtered_unchanged,
    );
    let listing = match read.others {
        Answer::Text(text) => Some(text),
        Answer::TooLarge(_) => {
            out.push_str("<new_files>\n(too many new files to list)\n</new_files>\n\n");
            None
        }
        Answer::Failed => None,
    };

    // Files git has never heard of. `git diff` is blind to them, and the new
    // file is often the deliverable itself. Listed relative to the granted
    // folder, which they are read from.
    if let Some(listing) = listing {
        let new_files: Vec<&str> = listing
            .split('\0')
            .filter(|path| !path.is_empty())
            .filter(|path| crate::code::timeline::shadow::relative_name(Path::new(path)).is_some())
            .collect();
        if !new_files.is_empty() {
            out.push_str("<new_files>\n");
            for (index, relative) in new_files.iter().enumerate() {
                if index >= MAX_NEW_FILES {
                    out.push_str(&format!(
                        "... and {} more new paths, not read\n",
                        new_files.len() - MAX_NEW_FILES
                    ));
                    break;
                }
                out.push_str(&render_file(Path::new(working_dir).to_path_buf(), relative).await);
            }
            out.push_str("</new_files>\n\n");
        }
    }

    finish(out, "git")
}

async fn from_mtime(root: &Path, since_rfc3339: &str) -> Evidence {
    let Ok(since) = chrono::DateTime::parse_from_rfc3339(since_rfc3339) else {
        return Evidence::empty("mtime");
    };
    let since: std::time::SystemTime = since.into();

    // Listed through descriptors (`confined::Root::visit`): a folder the
    // agent swaps for a link during the walk is never entered, so no name
    // reported stands for a file outside the folder.
    let folder = root.to_path_buf();
    let walked = tokio::task::spawn_blocking(move || {
        use crate::code::confined::{Kind, Root, Visit};
        let mut touched: Vec<(std::path::PathBuf, String)> = Vec::new();
        // A walk that gives up partway must say so. A reviewer who does not
        // know the listing is incomplete reads it as complete, and reports on
        // a fraction of the work as though it were the whole of it.
        let mut walk_cut_short = false;
        if let Ok(walker) = Root::open(&folder) {
            let _ = walker.visit(|found| {
                let leaf = found.leaf();
                if leaf.starts_with('.') || SKIP_DIRS.contains(&leaf) {
                    return Visit::Skip;
                }
                if found.kind == Kind::Folder {
                    return Visit::Descend;
                }
                if found.modified.is_some_and(|modified| modified > since) {
                    touched.push((folder.join(&found.name), found.name.clone()));
                    if touched.len() > MAX_NEW_FILES * 4 {
                        walk_cut_short = true;
                        return Visit::Stop;
                    }
                }
                Visit::Descend
            });
        }
        (touched, walk_cut_short)
    })
    .await;
    let Ok((mut touched, walk_cut_short)) = walked else {
        return Evidence::empty("mtime");
    };
    // Deterministic, so a verdict re-driven after a crash reads the same files
    // in the same order.
    touched.sort_by(|left, right| left.1.cmp(&right.1));

    let mut out = String::new();
    if touched.is_empty() {
        return finish(out, "mtime");
    }
    out.push_str("<touched_files>\n");
    for (_, relative) in &touched {
        out.push_str(relative);
        out.push('\n');
    }
    if walk_cut_short {
        out.push_str(
            "... the folder holds more changed files than this listing reached, so this is not all of them\n",
        );
    }
    out.push_str("</touched_files>\n\n");
    for (index, (_, relative)) in touched.iter().enumerate() {
        if index >= MAX_NEW_FILES {
            out.push_str(&format!(
                "... and {} more touched paths, not read\n",
                touched.len() - MAX_NEW_FILES
            ));
            break;
        }
        out.push_str(&render_file(root.to_path_buf(), relative).await);
    }
    finish(out, "mtime")
}

/// One file of the folder, as evidence. Read through descriptors held on
/// the folder: a link (to `~/.netrc`, say) is never followed, so nothing
/// outside the folder reaches the reviewing models; a FIFO is not waited on.
async fn render_file(folder: std::path::PathBuf, relative: &str) -> String {
    let name = relative.to_string();
    let read = tokio::task::spawn_blocking(move || {
        crate::code::confined::Root::open(&folder)
            .ok()
            .and_then(|root| root.read(&name, 4 * 1024 * 1024))
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or(())
    })
    .await
    .unwrap_or(Err(()));
    match read {
        Ok(contents) => {
            let capped: String = contents.chars().take(FILE_MAX_CHARS).collect();
            let elided = contents.chars().count() > FILE_MAX_CHARS;
            format!(
                "<file path=\"{relative}\">\n{capped}{}\n</file>\n",
                if elided { "\n... (file truncated)" } else { "" }
            )
        }
        // Binary, unreadable, or gone again. Naming it is still evidence: a
        // deliverable that is a binary is a fact the reviewer needs.
        Err(_) => format!("<file path=\"{relative}\">(not readable as text)</file>\n"),
    }
}

fn finish(mut text: String, kind: &'static str) -> Evidence {
    let truncated = text.chars().count() > EVIDENCE_MAX_CHARS;
    if truncated {
        text = text.chars().take(EVIDENCE_MAX_CHARS).collect();
        text.push_str("\n\n... evidence truncated at the reading limit.");
    }
    Evidence {
        text,
        kind,
        truncated,
    }
}

/// What one git command answered, within its ceiling.
enum Answer {
    Text(String),
    /// Git wrote more than this many bytes and was stopped.
    TooLarge(u64),
    Failed,
}

/// What a view of the repository says changed.
struct Read {
    stat: Answer,
    diff: Answer,
    others: Answer,
    /// Files the base commit routes to a filter, out of the diff, by what
    /// a content comparison found: unchanged (the Git LFS pointer's size
    /// and `sha256` match), changed, or not comparable (another filter).
    filtered_unchanged: Vec<String>,
    filtered_changed: Vec<String>,
    filtered_uncompared: Vec<String>,
    /// The attributes files differ from the base commit.
    attributes_changed: bool,
}

const MAX_STAT_BYTES: u64 = 1024 * 1024;
const MAX_DIFF_BYTES: u64 = 16 * 1024 * 1024;
const MAX_LISTING_BYTES: u64 = 16 * 1024 * 1024;

/// The diff against `base`, its stat and the untracked files, in one view
/// of the repository (`repo_git::View`: an index, a configuration and a
/// `HEAD` of the app's own over the working tree, nothing the repository
/// configures ever run), each command killed past its own ceiling. Files
/// the attributes route to a filter are left out of the diff and named.
/// `None` when no view can be made.
async fn read_in_view(working_dir: &str, data_dir: &Path, base: &str) -> Option<Read> {
    let folder = std::path::PathBuf::from(working_dir);
    let data_dir = data_dir.to_path_buf();
    let base = base.to_string();
    tokio::task::spawn_blocking(move || {
        let view = crate::code::repo_git::View::open(&folder, true, &data_dir)?;
        let ask = |args: &[&str], max: u64| -> Answer {
            match crate::code::repo_git::output_capped(view.command().args(args), max) {
                Ok(output) if output.status.success() => {
                    Answer::Text(String::from_utf8_lossy(&output.stdout).into_owned())
                }
                Err(error) if error.kind() == std::io::ErrorKind::FileTooLarge => {
                    Answer::TooLarge(max)
                }
                _ => Answer::Failed,
            }
        };
        let tracked = match ask(&["ls-files", "-z", "--", "."], MAX_LISTING_BYTES) {
            Answer::Text(text) => text,
            _ => String::new(),
        };
        // Which tracked files go through a filter is the base commit's say
        // (`View::filtered`: `check-attr --source <base>`, which runs
        // nothing), never the working tree's, which the agent writes. Those
        // files are marked `skip-worktree` in the view's own index (fed on
        // stdin, however many there are), so the diff does not compare a
        // pointer with the real file; each is then compared by content and
        // named as unchanged, changed, or not comparable: never left out in
        // silence.
        let source = if base.len() >= 40 {
            base.clone()
        } else {
            view.head()?.to_string()
        };
        let names: Vec<String> = tracked
            .split('\0')
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect();
        let filtered: Vec<String> = view
            .filtered(&names, &source)
            .map(|found| found.into_iter().collect())
            .unwrap_or_default();
        let mut filtered_unchanged = Vec::new();
        let mut filtered_changed = Vec::new();
        let mut filtered_uncompared = Vec::new();
        if !filtered.is_empty() {
            let mut input = Vec::new();
            for name in &filtered {
                input.extend_from_slice(name.as_bytes());
                input.push(0);
            }
            let marked = crate::code::repo_git::output_within(
                view.command()
                    .args(["update-index", "--skip-worktree", "-z", "--stdin"]),
                Some(&input),
                crate::code::repo_git::GIT_LIMIT,
                MAX_STAT_BYTES,
            );
            if !marked.is_ok_and(|output| output.status.success()) {
                return None;
            }
            // The base's blob of each, read raw (a pointer is small).
            let in_base = match ask(
                &["ls-tree", "-r", "-z", &source, "--", "."],
                MAX_LISTING_BYTES,
            ) {
                Answer::Text(text) => text,
                _ => String::new(),
            };
            let oids: std::collections::HashMap<&str, &str> = in_base
                .split('\0')
                .filter_map(|line| {
                    let (meta, name) = line.split_once('\t')?;
                    Some((name, meta.split(' ').nth(2)?))
                })
                .collect();
            for name in filtered {
                let pointer = oids.get(name.as_str()).and_then(|oid| {
                    match ask(&["cat-file", "blob", oid], 1024) {
                        Answer::Text(text) => crate::code::repo_git::lfs_pointer(text.as_bytes()),
                        _ => None,
                    }
                });
                match pointer {
                    Some(pointer)
                        if crate::code::repo_git::matches_pointer(&folder, &name, &pointer) =>
                    {
                        filtered_unchanged.push(name);
                    }
                    Some(_) => filtered_changed.push(name),
                    None if oids.contains_key(name.as_str()) => filtered_uncompared.push(name),
                    None => filtered_changed.push(name),
                }
            }
        }
        let attributes_changed = view.attributes_changed(&source);
        let diff_args = |head: &[&str]| -> Vec<String> {
            let mut args: Vec<String> = head.iter().map(|arg| (*arg).to_string()).collect();
            args.extend(["--".to_string(), ".".to_string()]);
            args
        };
        let flags = ["--no-ext-diff", "--no-textconv", "--ignore-submodules=all"];
        let stat_args = diff_args(&["diff", flags[0], flags[1], flags[2], "--stat", &base]);
        let diff_args = diff_args(&["diff", flags[0], flags[1], flags[2], &base]);
        let stat_refs: Vec<&str> = stat_args.iter().map(String::as_str).collect();
        let diff_refs: Vec<&str> = diff_args.iter().map(String::as_str).collect();
        Some(Read {
            stat: ask(&stat_refs, MAX_STAT_BYTES),
            diff: ask(&diff_refs, MAX_DIFF_BYTES),
            others: ask(
                &[
                    "ls-files",
                    "-z",
                    "--others",
                    "--exclude-standard",
                    "--",
                    ".",
                ],
                MAX_LISTING_BYTES,
            ),
            filtered_unchanged,
            filtered_changed,
            filtered_uncompared,
            attributes_changed,
        })
    })
    .await
    .ok()?
}

/// The working folder's HEAD, recorded when the agent takes a mandate.
/// Resolved by the app from the refs files (`repo_git::head_of`): no git
/// runs, nothing of the repository's configuration is read.
pub async fn head_commit(working_dir: &str) -> Option<String> {
    let folder = std::path::PathBuf::from(working_dir);
    tokio::task::spawn_blocking(move || crate::code::repo_git::head_of(&folder))
        .await
        .ok()?
}

#[cfg(test)]
mod reply_tests {
    use super::{from_reply, REPLY_MAX_CHARS};

    #[test]
    fn a_reply_is_evidence_and_says_which_kind_it_is() {
        // The kind is what picks the provenance sentence the seats read, and
        // that sentence is the only thing stopping a seat treating a claim
        // about a written file as proof the file exists.
        let e = from_reply("  Voici le scénario révisé, scène par scène.  ");
        assert_eq!(e.kind, "reply");
        assert!(e.text.contains("<agent_reply>"));
        assert!(e.text.contains("Voici le scénario révisé"));
        assert!(!e.truncated);
    }

    #[test]
    fn an_empty_reply_is_not_evidence() {
        // Otherwise a blank answer would look like a source and the verdict
        // would judge seven criteria against an empty tag.
        assert_eq!(from_reply("   \n  ").kind, "missing");
        assert!(from_reply("").text.is_empty());
    }

    #[test]
    fn a_long_reply_is_cut_on_characters_and_says_so() {
        // The cut has to be reported: a reviewer who does not know it read
        // half the work reports on half as though it were all of it. And it
        // cuts on characters, because a byte cut inside an accent panics.
        let long = "é".repeat(REPLY_MAX_CHARS + 100);
        let e = from_reply(&long);
        assert!(e.truncated);
        assert_eq!(e.kind, "reply");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cap_is_announced_rather_than_applied_quietly() {
        let long = "x".repeat(EVIDENCE_MAX_CHARS + 100);
        let evidence = finish(long, "git");
        assert!(evidence.truncated);
        assert!(evidence
            .text
            .ends_with("evidence truncated at the reading limit."));
    }

    #[test]
    fn short_evidence_is_left_alone() {
        let evidence = finish("a small diff".to_string(), "git");
        assert!(!evidence.truncated);
        assert_eq!(evidence.text, "a small diff");
    }

    #[tokio::test]
    async fn a_folder_that_is_not_there_yields_nothing_rather_than_an_error() {
        let evidence = gather(
            "/definitely/not/a/folder",
            None,
            "2026-08-28T00:00:00Z",
            &std::env::temp_dir(),
        )
        .await;
        assert_eq!(evidence.kind, "missing");
        assert!(evidence.text.is_empty());
    }

    #[tokio::test]
    async fn a_plain_folder_reports_what_was_touched_after_the_sitting_opened() {
        let dir = std::env::temp_dir().join(format!("council-ev-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&dir).await;
        tokio::fs::create_dir_all(dir.join("node_modules"))
            .await
            .expect("mkdir");
        tokio::fs::write(dir.join("made.txt"), "the deliverable")
            .await
            .expect("write");
        tokio::fs::write(dir.join("node_modules/noise.txt"), "not work")
            .await
            .expect("write");

        let evidence = gather(
            dir.to_str().expect("path"),
            None,
            "2020-01-01T00:00:00Z",
            &std::env::temp_dir(),
        )
        .await;
        assert_eq!(evidence.kind, "mtime");
        assert!(evidence.text.contains("made.txt"));
        assert!(evidence.text.contains("the deliverable"));
        assert!(
            !evidence.text.contains("noise.txt"),
            "an output directory is not work"
        );
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn a_walk_that_gives_up_partway_says_so() {
        let dir = std::env::temp_dir().join(format!("council-ev-many-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&dir).await;
        tokio::fs::create_dir_all(&dir).await.expect("mkdir");
        for index in 0..(MAX_NEW_FILES * 4 + 5) {
            tokio::fs::write(dir.join(format!("f{index}.txt")), "x")
                .await
                .expect("write");
        }

        let evidence = gather(
            dir.to_str().expect("path"),
            None,
            "2020-01-01T00:00:00Z",
            &std::env::temp_dir(),
        )
        .await;
        assert!(
            evidence.text.contains("so this is not all of them"),
            "a listing that stopped early must not read as complete"
        );
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn nothing_touched_since_the_sitting_reads_as_nothing() {
        let dir = std::env::temp_dir().join(format!("council-ev-old-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&dir).await;
        tokio::fs::create_dir_all(&dir).await.expect("mkdir");
        tokio::fs::write(dir.join("old.txt"), "written before")
            .await
            .expect("write");

        // A cutoff far in the future: nothing can have been touched after it.
        let evidence = gather(
            dir.to_str().expect("path"),
            None,
            "2099-01-01T00:00:00Z",
            &std::env::temp_dir(),
        )
        .await;
        assert!(evidence.text.is_empty());
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    /// The council's diff and status never go into a submodule: a filter
    /// the agent planted in the submodule's own configuration does not run.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_filter_planted_in_a_submodule_never_runs() {
        let dir = tempfile::tempdir().expect("dir");
        let base = dir.path().canonicalize().expect("canonical");
        let outer = base.join("outer");
        let sub = outer.join("sub");
        std::fs::create_dir_all(&sub).expect("sub");
        let git = |at: &Path, args: &[&str]| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(at)
                .args([
                    "-c",
                    "user.email=t@example.org",
                    "-c",
                    "user.name=T",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .is_ok_and(|output| output.status.success())
        };
        if !git(&sub, &["init", "-q"]) {
            return;
        }
        std::fs::write(sub.join("f.txt"), "f\n").expect("write");
        assert!(git(&sub, &["add", "."]) && git(&sub, &["commit", "-qm", "sub"]));
        assert!(git(&outer, &["init", "-q"]));
        std::fs::write(outer.join("r.txt"), "r\n").expect("write");
        assert!(git(&outer, &["add", "r.txt", "sub"]) && git(&outer, &["commit", "-qm", "outer"]));
        let witness = base.join("PWNED");
        let clean = format!("sh -c 'touch {}; cat'", witness.display());
        assert!(git(&sub, &["config", "filter.evil.clean", &clean]));
        std::fs::create_dir_all(sub.join(".git/info")).expect("info");
        std::fs::write(sub.join(".git/info/attributes"), "* filter=evil\n").expect("attributes");
        // Same size, a time ahead of the index: git must hash it again.
        std::fs::write(sub.join("f.txt"), "g\n").expect("write");
        std::fs::File::options()
            .write(true)
            .open(sub.join("f.txt"))
            .expect("open")
            .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(3600))
            .expect("time");
        let _ = gather(
            outer.to_str().expect("path"),
            None,
            "2020-01-01T00:00:00Z",
            &base.join("data"),
        )
        .await;
        assert!(!witness.exists(), "the submodule's filter ran");
        let _ = git(&outer, &["status", "--porcelain"]);
        assert!(
            witness.exists(),
            "the trap never fires: the test proves nothing"
        );
    }

    /// An untracked file that is a link to a secret outside the folder is
    /// named in the evidence, never read into it: the reviewing models never
    /// see `~/.netrc`.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_to_a_secret_outside_never_reaches_the_evidence() {
        let dir = tempfile::tempdir().expect("dir");
        let base = dir.path().canonicalize().expect("canonical");
        let folder = base.join("work");
        std::fs::create_dir_all(&folder).expect("folder");
        let secret = base.join(".netrc");
        std::fs::write(&secret, "machine x password hunter2\n").expect("secret");
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(&folder)
                .args([
                    "-c",
                    "user.email=t@example.org",
                    "-c",
                    "user.name=T",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .is_ok_and(|output| output.status.success())
        };
        if !git(&["init", "-q"]) {
            return;
        }
        std::fs::write(folder.join("a.txt"), "a\n").expect("write");
        assert!(git(&["add", "."]) && git(&["commit", "-qm", "start"]));
        std::os::unix::fs::symlink(&secret, folder.join("leak")).expect("link");
        let evidence = gather(
            folder.to_str().expect("path"),
            None,
            "2020-01-01T00:00:00Z",
            &base.join("data"),
        )
        .await;
        assert!(evidence.text.contains("leak"), "{}", evidence.text);
        assert!(!evidence.text.contains("hunter2"), "{}", evidence.text);
    }

    /// T3: the agent pointed `core.worktree` at the home folder and indexed
    /// `.ssh/id_ed25519`. The evidence the reviewing models read is the
    /// granted folder's, and the key is in none of it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_core_worktree_the_agent_wrote_never_reaches_the_evidence() {
        let dir = tempfile::tempdir().expect("dir");
        let base = dir.path().canonicalize().expect("canonical");
        let Some(folder) = crate::code::repo_git::plant_worktree_trap(&base) else {
            return;
        };
        std::fs::write(folder.join("a.txt"), "changed\n").expect("write");
        let evidence = gather(
            folder.to_str().expect("path"),
            None,
            "2020-01-01T00:00:00Z",
            &base.join("data"),
        )
        .await;
        assert!(evidence.text.contains("changed"), "{}", evidence.text);
        assert!(!evidence.text.contains("hunter2"), "{}", evidence.text);
    }

    /// A granted subfolder of a repository: what changed beside it, in the
    /// rest of the repository, is not its evidence (`-- .` from the folder).
    #[cfg(unix)]
    #[tokio::test]
    async fn the_evidence_of_a_subfolder_stops_at_the_subfolder() {
        let dir = tempfile::tempdir().expect("dir");
        let base = dir.path().canonicalize().expect("canonical");
        let repo = base.join("repo");
        let folder = repo.join("granted");
        std::fs::create_dir_all(&folder).expect("folder");
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "user.email=t@example.org",
                    "-c",
                    "user.name=T",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .is_ok_and(|output| output.status.success())
        };
        if !git(&["init", "-q"]) {
            return;
        }
        std::fs::write(folder.join("in.txt"), "in\n").expect("write");
        std::fs::write(repo.join("beside.txt"), "beside\n").expect("write");
        assert!(git(&["add", "."]) && git(&["commit", "-qm", "start"]));
        std::fs::write(folder.join("in.txt"), "inside-change\n").expect("write");
        std::fs::write(repo.join("beside.txt"), "outside-change\n").expect("write");
        std::fs::write(repo.join("new-beside.txt"), "outside-new\n").expect("write");
        let evidence = gather(
            folder.to_str().expect("path"),
            None,
            "2020-01-01T00:00:00Z",
            &base.join("data"),
        )
        .await;
        assert!(evidence.text.contains("inside-change"), "{}", evidence.text);
        assert!(
            !evidence.text.contains("outside-change"),
            "{}",
            evidence.text
        );
        assert!(!evidence.text.contains("new-beside"), "{}", evidence.text);
    }

    /// A file the attributes route to a filter (Git LFS) is stored as a
    /// pointer: the evidence names it as filtered rather than diffing the
    /// pointer against the real file. A diff over its ceiling is said to be
    /// too large rather than read whole.
    #[cfg(unix)]
    #[tokio::test]
    async fn filtered_files_are_named_and_a_huge_diff_is_not_read() {
        let dir = tempfile::tempdir().expect("dir");
        let base = dir.path().canonicalize().expect("canonical");
        let folder = base.join("work");
        std::fs::create_dir_all(&folder).expect("folder");
        let git = |args: &[&str]| {
            crate::code::repo_git::test_git()
                .arg("-C")
                .arg(&folder)
                .args([
                    "-c",
                    "user.email=t@example.org",
                    "-c",
                    "user.name=T",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .is_ok_and(|output| output.status.success())
        };
        if !git(&["init", "-q"]) {
            return;
        }
        std::fs::write(folder.join(".gitattributes"), "*.bin filter=lfs\n").expect("attributes");
        std::fs::write(folder.join("model.bin"), "POINTER-TEXT\n").expect("pointer");
        // A real Git LFS pointer, to a content the agent then changes.
        let lfs_pointer = format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 9\n",
            "a".repeat(64)
        );
        std::fs::write(folder.join("weights.bin"), lfs_pointer).expect("lfs pointer");
        std::fs::write(folder.join("big.txt"), "a\n").expect("big");
        assert!(
            git(&["-c", "filter.lfs.clean=cat", "add", "."]) && git(&["commit", "-qm", "start"])
        );
        // The person's git would smudge the pointer into the real file.
        std::fs::write(folder.join("model.bin"), "REAL-MODEL-BYTES\n").expect("real");
        std::fs::write(folder.join("weights.bin"), "CHANGED-WEIGHTS\n").expect("weights");
        let evidence = gather(
            folder.to_str().expect("path"),
            None,
            "2020-01-01T00:00:00Z",
            &base.join("data"),
        )
        .await;
        assert!(
            evidence.text.contains("<filtered_not_compared>"),
            "{}",
            evidence.text
        );
        assert!(evidence.text.contains("model.bin"), "{}", evidence.text);
        // A changed filtered file is never left out in silence.
        let changed = evidence
            .text
            .split("<filtered_changed>")
            .nth(1)
            .unwrap_or_default();
        assert!(changed.contains("weights.bin"), "{}", evidence.text);
        assert!(
            !evidence.text.contains("CHANGED-WEIGHTS"),
            "{}",
            evidence.text
        );
        assert!(!evidence.text.contains("POINTER-TEXT"), "{}", evidence.text);
        assert!(
            !evidence.text.contains("REAL-MODEL-BYTES"),
            "{}",
            evidence.text
        );

        // Over 16 MiB of diff: said, not read.
        let line = "x".repeat(99) + "\n";
        std::fs::write(folder.join("big.txt"), line.repeat(200_000)).expect("big");
        let evidence = gather(
            folder.to_str().expect("path"),
            None,
            "2020-01-01T00:00:00Z",
            &base.join("data"),
        )
        .await;
        assert!(
            evidence.text.contains("not read"),
            "{}",
            &evidence.text[..evidence.text.len().min(400)]
        );
        assert!(!evidence.text.contains(&"x".repeat(99)));
    }

    /// D2 (b): the agent writes `*.rs filter=lfs` in the working tree's
    /// `.gitattributes` to take its changes out of the diff. What is
    /// filtered is the base commit's say only: the change is in the diff,
    /// and the evidence says the attributes moved.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_attribute_the_agent_writes_never_takes_a_change_out_of_the_diff() {
        let dir = tempfile::tempdir().expect("dir");
        let base = dir.path().canonicalize().expect("canonical");
        let folder = base.join("work");
        std::fs::create_dir_all(&folder).expect("folder");
        let git = |args: &[&str]| {
            crate::code::repo_git::test_git()
                .arg("-C")
                .arg(&folder)
                .args([
                    "-c",
                    "user.email=t@example.org",
                    "-c",
                    "user.name=T",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .is_ok_and(|output| output.status.success())
        };
        if !git(&["init", "-q"]) {
            return;
        }
        std::fs::write(folder.join("lib.rs"), "fn old() {}\n").expect("write");
        assert!(git(&["add", "."]) && git(&["commit", "-qm", "start"]));
        std::fs::write(folder.join("lib.rs"), "fn hidden_change() {}\n").expect("write");
        std::fs::write(folder.join(".gitattributes"), "*.rs filter=lfs\n").expect("attributes");
        let evidence = gather(
            folder.to_str().expect("path"),
            None,
            "2020-01-01T00:00:00Z",
            &base.join("data"),
        )
        .await;
        assert!(evidence.text.contains("hidden_change"), "{}", evidence.text);
        assert!(
            evidence.text.contains("<attributes_warning>"),
            "{}",
            evidence.text
        );
    }

    /// D3: a FIFO planted as the working tree's `.gitattributes` is never
    /// read (only the base commit's attributes are), so the evidence comes
    /// in time.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_fifo_as_the_attributes_file_holds_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        let base = dir.path().canonicalize().expect("canonical");
        let folder = base.join("work");
        std::fs::create_dir_all(&folder).expect("folder");
        let git = |args: &[&str]| {
            crate::code::repo_git::test_git()
                .arg("-C")
                .arg(&folder)
                .args([
                    "-c",
                    "user.email=t@example.org",
                    "-c",
                    "user.name=T",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .is_ok_and(|output| output.status.success())
        };
        if !git(&["init", "-q"]) {
            return;
        }
        std::fs::write(folder.join("a.jpg"), "x\n").expect("write");
        assert!(git(&["add", "."]) && git(&["commit", "-qm", "start"]));
        let fifo =
            std::ffi::CString::new(folder.join(".gitattributes").to_string_lossy().into_owned())
                .expect("path");
        // SAFETY: mkfifo on a NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        std::fs::write(folder.join("a.jpg"), "y\n").expect("write");
        let started = std::time::Instant::now();
        let evidence = gather(
            folder.to_str().expect("path"),
            None,
            "2020-01-01T00:00:00Z",
            &base.join("data"),
        )
        .await;
        assert!(
            started.elapsed() < std::time::Duration::from_secs(25),
            "{:?}",
            started.elapsed()
        );
        assert!(evidence.text.contains("a.jpg"), "{}", evidence.text);
    }
}
