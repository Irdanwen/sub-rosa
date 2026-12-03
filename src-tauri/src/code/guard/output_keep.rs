//! A run's kept tool outputs, saved before its folders go (L307).
//!
//! A jailed run of the CLI keeps a long tool result in
//! `<run's temp folder>/hermes-results/<call id>.txt` and says so with a
//! `tool.output_saved` event. The run's temp folder is removed at its end
//! (lot C8.1, pass 5), so the person could no longer read what the event
//! named. Before it goes, the files are copied to
//! `<data>/code-cli/outputs/<run folder's name>/`, a private folder of the
//! app, and the CLI says where on its error stream.
//!
//! What is read is the run's own folder and nothing else: the names come from
//! listing `hermes-results` inside it, never from a path the runtime reported
//! (the agent writes there, and a `tool.output_saved` path is text it could
//! have shaped). A name must be one the runtime makes (`[A-Za-z0-9_.-]`, ending
//! `.txt`, never `.` or `..`), each folder on the way and each file is opened
//! without following a link (`confined::Root`), only a regular file is read,
//! a file over [`MAX_KEPT_BYTES`] is left out and said, and the copy never
//! replaces a file (`write_new_file`).

use std::path::{Path, PathBuf};

use crate::code::confined::{Kind, Mode, Root};

use super::output::RESULTS_DIR;

/// The folder of the data folder's `code-cli` where the copies go.
pub const KEPT_DIR: &str = "outputs";
/// The most one kept output may weigh; a larger file is not copied.
pub const MAX_KEPT_BYTES: u64 = 16 * 1024 * 1024;
/// The most files copied for one run.
pub const MAX_KEPT_FILES: usize = 200;
/// The most bytes copied for one run.
pub const MAX_KEPT_TOTAL: u64 = 128 * 1024 * 1024;
/// How many runs' copies stay; the older ones go when a run keeps its own.
pub const KEPT_RUNS: usize = 20;
/// The longest name accepted (the runtime's stem is cut at 120).
const MAX_NAME: usize = 140;
/// The most entries said one by one to the person: a folder the agent filled
/// with names the runtime never gives must not fill the app's memory with
/// sentences, so the rest are counted in one.
const MAX_SAID: usize = 20;

/// What a run kept.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// The folder the files were copied into, when any was.
    pub folder: Option<PathBuf>,
    /// The names copied.
    pub copied: Vec<String>,
    /// The entries left out, with the reason, for the person.
    pub left_out: Vec<String>,
}

impl Kept {
    /// The sentences the CLI says at the end of the run (none when nothing
    /// was there).
    #[must_use]
    pub fn sentences(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(folder) = &self.folder {
            out.push(format!(
                "{} tool output(s) the run kept in files were copied to {} (the paths in the run's events name its own folder, removed with the run).",
                self.copied.len(),
                folder.display()
            ));
        }
        out.extend(self.left_out.iter().cloned());
        out
    }
}

/// Whether `stem` is, up to its first dot, a name Windows keeps for a device
/// (`CON.txt` opens the console, `NUL.txt` swallows what it is given).
fn is_device_name(stem: &str) -> bool {
    let first = stem.split('.').next().unwrap_or(stem).to_ascii_uppercase();
    matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (first.len() == 4
            && (first.starts_with("COM") || first.starts_with("LPT"))
            && first.as_bytes()[3].is_ascii_digit())
}

/// Whether `name` is a file name the runtime gives a kept output.
#[must_use]
pub fn is_output_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".txt") else {
        return false;
    };
    if cfg!(windows) && is_device_name(stem) {
        return false;
    }
    !stem.is_empty()
        && name.len() <= MAX_NAME
        && !stem.chars().all(|c| c == '.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Copies the kept outputs of the run folder `run_tmp` to
/// `<data_dir>/code-cli/outputs/<its name>/`. Best effort: a failure leaves
/// the file where it is (it goes with the run) and is said in `left_out`.
#[must_use]
pub fn keep(run_tmp: &Path, data_dir: &Path) -> Kept {
    keep_within(run_tmp, data_dir, MAX_KEPT_FILES, MAX_KEPT_TOTAL)
}

/// Adds `text` to what is said, up to [`MAX_SAID`] sentences: past them only
/// the number of the others is kept.
fn say(kept: &mut Kept, unsaid: &mut usize, text: String) {
    if kept.left_out.len() < MAX_SAID {
        kept.left_out.push(text);
    } else {
        *unsaid += 1;
    }
}

/// [`keep`] with the bounds of count and total weight named (the tests').
fn keep_within(run_tmp: &Path, data_dir: &Path, max_files: usize, max_total: u64) -> Kept {
    let mut kept = Kept::default();
    let mut unsaid = 0usize;
    keep_into(
        run_tmp,
        data_dir,
        max_files,
        max_total,
        &mut kept,
        &mut unsaid,
    );
    if unsaid > 0 {
        kept.left_out
            .push(format!("{unsaid} more entries were left out."));
    }
    kept
}

fn keep_into(
    run_tmp: &Path,
    data_dir: &Path,
    max_files: usize,
    max_total: u64,
    kept: &mut Kept,
    unsaid: &mut usize,
) {
    let Some(label) = run_tmp.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    // Nothing there is the common case: no message, no folder.
    let Ok(run) = Root::open(run_tmp) else {
        return;
    };
    match run.kind(RESULTS_DIR) {
        Ok(Kind::Folder) => {}
        Ok(Kind::Missing) => return,
        Ok(_) | Err(_) => {
            say(
                kept,
                unsaid,
                format!(
                "The run's {RESULTS_DIR} entry is not a folder: its kept outputs were not copied."
            ),
            );
            return;
        }
    }
    let Ok(results) = Root::open(&run_tmp.join(RESULTS_DIR)) else {
        say(
            kept,
            unsaid,
            format!(
            "The run's {RESULTS_DIR} folder could not be opened: its kept outputs were not copied."
        ),
        );
        return;
    };
    let Ok(mut names) = results.names() else {
        return;
    };
    names.sort();
    let mut dest: Option<Root> = None;
    let mut total = 0u64;
    for name in names {
        if !is_output_name(&name) {
            say(kept, unsaid, format!(
                "An entry of the run's {RESULTS_DIR} folder has a name the runtime never gives: it was not copied."
            ));
            continue;
        }
        if results.kind(&name).ok() != Some(Kind::File) {
            say(
                kept,
                unsaid,
                format!("{name} is not a regular file (a link or a folder): it was not copied."),
            );
            continue;
        }
        if kept.copied.len() >= max_files {
            say(
                kept,
                unsaid,
                format!("More than {max_files} kept outputs: the rest were not copied."),
            );
            break;
        }
        // The size is asked of the entry first (not followed): a sparse file
        // of any size the agent made is never read to find it too large.
        if results
            .stat(&name)
            .is_some_and(|found| found.size > MAX_KEPT_BYTES)
        {
            say(
                kept,
                unsaid,
                format!(
                    "{name} is over {} MiB: it was not copied.",
                    MAX_KEPT_BYTES / (1024 * 1024)
                ),
            );
            continue;
        }
        let Some(bytes) = results.read(&name, MAX_KEPT_BYTES.saturating_add(1)) else {
            say(
                kept,
                unsaid,
                format!("{name} could not be read: it was not copied."),
            );
            continue;
        };
        let size = bytes.len() as u64;
        if size > MAX_KEPT_BYTES {
            say(
                kept,
                unsaid,
                format!(
                    "{name} is over {} MiB: it was not copied.",
                    MAX_KEPT_BYTES / (1024 * 1024)
                ),
            );
            continue;
        }
        if total.saturating_add(size) > max_total {
            say(
                kept,
                unsaid,
                format!(
                    "The run's kept outputs pass {} MiB: {name} and the rest were not copied.",
                    max_total / (1024 * 1024)
                ),
            );
            break;
        }
        if dest.is_none() {
            match open_destination(data_dir, label) {
                Ok((root, folder)) => {
                    kept.folder = Some(folder);
                    dest = Some(root);
                }
                Err(error) => {
                    say(kept, unsaid, format!(
                        "The folder for the kept outputs could not be made ({error}): they were not copied."
                    ));
                    return;
                }
            }
        }
        let Some(root) = dest.as_ref() else {
            return;
        };
        match root.write_new_file(&name, &bytes, Mode::Keep) {
            Ok(()) => {
                total += size;
                kept.copied.push(name);
            }
            Err(error) => say(
                kept,
                unsaid,
                format!("{name} could not be copied ({error})."),
            ),
        }
    }
    if kept.copied.is_empty() {
        kept.folder = None;
    }
}

/// `<data>/code-cli/outputs/<label>`, made private, after the older runs'
/// copies beyond [`KEPT_RUNS`] are removed.
fn open_destination(data_dir: &Path, label: &str) -> std::io::Result<(Root, PathBuf)> {
    let base = data_dir.join(crate::hermes_bridge::headless::CODE_CLI_DIR);
    let outputs = base.join(KEPT_DIR);
    std::fs::create_dir_all(&outputs)?;
    private(&outputs)?;
    trim_older(&outputs, label);
    let folder = outputs.join(label);
    if folder.symlink_metadata().is_ok_and(|meta| !meta.is_dir()) {
        return Err(std::io::Error::other("a link or a file is in its place"));
    }
    std::fs::create_dir_all(&folder)?;
    private(&folder)?;
    let root = Root::open(&folder)?;
    Ok((root, folder))
}

#[cfg(unix)]
fn private(folder: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private(_folder: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Removes the oldest run folders of `outputs` so that, with `label`'s,
/// at most [`KEPT_RUNS`] stay. Only real folders named like a run's are
/// touched, never a link.
fn trim_older(outputs: &Path, label: &str) {
    let Ok(entries) = std::fs::read_dir(outputs) else {
        return;
    };
    let mut runs: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name != label && name.starts_with("sr-jc")
        })
        .filter_map(|entry| {
            let meta = entry.path().symlink_metadata().ok()?;
            meta.is_dir().then(|| {
                (
                    meta.modified().unwrap_or(std::time::UNIX_EPOCH),
                    entry.path(),
                )
            })
        })
        .collect();
    if runs.len() < KEPT_RUNS {
        return;
    }
    runs.sort();
    let excess = runs.len() + 1 - KEPT_RUNS;
    for (_, path) in runs.into_iter().take(excess) {
        let _ = std::fs::remove_dir_all(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_with(files: &[(&str, &[u8])]) -> (tempfile::TempDir, PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().canonicalize().unwrap().join("sr-jcab12");
        std::fs::create_dir_all(tmp.join(RESULTS_DIR)).unwrap();
        for (name, bytes) in files {
            std::fs::write(tmp.join(RESULTS_DIR).join(name), bytes).unwrap();
        }
        (dir, tmp, tempfile::tempdir().unwrap())
    }

    #[test]
    fn the_names_the_runtime_gives_are_accepted_and_nothing_else() {
        for good in ["call_1.txt", "toolu_01.abc-9.txt", "a_0123456789ab.txt"] {
            assert!(is_output_name(good), "{good}");
        }
        for bad in [
            "",
            ".txt",
            "..txt",
            "...txt",
            "a.sh",
            "a/b.txt",
            "a\\b.txt",
            "a b.txt",
            "é.txt",
            "a.txt\0",
            &format!("{}.txt", "a".repeat(140)),
        ] {
            assert!(!is_output_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_kept_output_is_copied_before_the_run_folder_goes() {
        let (_dir, tmp, data) = run_with(&[("call_1.txt", b"the whole output\n")]);
        let kept = keep(&tmp, data.path());
        let folder = data
            .path()
            .join("code-cli")
            .join("outputs")
            .join("sr-jcab12");
        assert_eq!(kept.folder.as_deref(), Some(folder.as_path()));
        assert_eq!(kept.copied, vec!["call_1.txt".to_string()]);
        assert!(kept.left_out.is_empty(), "{:?}", kept.left_out);
        assert_eq!(
            std::fs::read(folder.join("call_1.txt")).unwrap(),
            b"the whole output\n"
        );
        assert_eq!(kept.sentences().len(), 1);
        assert!(kept.sentences()[0].contains(&folder.display().to_string()));
    }

    #[test]
    fn a_run_that_kept_nothing_says_nothing_and_makes_no_folder() {
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().canonicalize().unwrap().join("sr-jcab12");
        std::fs::create_dir_all(&tmp).unwrap();
        let data = tempfile::tempdir().unwrap();
        let kept = keep(&tmp, data.path());
        assert_eq!(kept, Kept::default());
        assert!(kept.sentences().is_empty());
        assert!(!data.path().join("code-cli").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_never_followed_whatever_it_points_to() {
        let (dir, tmp, data) = run_with(&[("real.txt", b"mine\n")]);
        let secret = dir.path().join("secret");
        std::fs::write(&secret, b"never copied\n").unwrap();
        std::os::unix::fs::symlink(&secret, tmp.join(RESULTS_DIR).join("link.txt")).unwrap();
        let kept = keep(&tmp, data.path());
        assert_eq!(kept.copied, vec!["real.txt".to_string()]);
        assert!(kept.left_out.iter().any(|said| said.contains("link.txt")));
        let folder = data
            .path()
            .join("code-cli")
            .join("outputs")
            .join("sr-jcab12");
        assert!(!folder.join("link.txt").exists());
        // The results folder itself a link: nothing at all is read.
        let (dir, tmp, data) = run_with(&[]);
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("x.txt"), b"never copied\n").unwrap();
        std::fs::remove_dir(tmp.join(RESULTS_DIR)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, tmp.join(RESULTS_DIR)).unwrap();
        let kept = keep(&tmp, data.path());
        assert!(kept.copied.is_empty());
        assert!(kept.folder.is_none());
        assert!(!kept.left_out.is_empty());
        assert!(!data.path().join("code-cli").exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_run_folder_itself_a_link_reads_nothing() {
        let (dir, tmp, data) = run_with(&[("a.txt", b"x\n")]);
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(&tmp, &alias).unwrap();
        let kept = keep(&alias, data.path());
        assert!(kept.copied.is_empty());
        assert!(!data.path().join("code-cli").exists());
    }

    #[test]
    fn a_name_the_runtime_never_gives_is_left_out_and_said() {
        let (_dir, tmp, data) =
            run_with(&[("ok.txt", b"1\n"), ("..txt", b"2\n"), ("script.sh", b"3\n")]);
        let kept = keep(&tmp, data.path());
        assert_eq!(kept.copied, vec!["ok.txt".to_string()]);
        assert_eq!(kept.left_out.len(), 2, "{:?}", kept.left_out);
    }

    #[test]
    fn a_file_over_the_bound_is_left_out_and_said_never_cut() {
        let big = vec![b'x'; usize::try_from(MAX_KEPT_BYTES).unwrap() + 1];
        let (_dir, tmp, data) = run_with(&[("big.txt", &big), ("small.txt", b"s\n")]);
        let kept = keep(&tmp, data.path());
        assert_eq!(kept.copied, vec!["small.txt".to_string()]);
        assert!(kept.left_out.iter().any(|said| said.contains("big.txt")));
        let exact = vec![b'y'; usize::try_from(MAX_KEPT_BYTES).unwrap()];
        let (_dir, tmp, data) = run_with(&[("exact.txt", &exact)]);
        assert_eq!(
            keep(&tmp, data.path()).copied,
            vec!["exact.txt".to_string()]
        );
    }

    #[test]
    fn the_count_and_the_total_weight_of_a_runs_copies_are_bounded() {
        let (_dir, tmp, data) =
            run_with(&[("a.txt", b"1234"), ("b.txt", b"1234"), ("c.txt", b"1234")]);
        // Two files at most: the third is left out, said.
        let kept = keep_within(&tmp, data.path(), 2, 1024);
        assert_eq!(kept.copied, vec!["a.txt".to_string(), "b.txt".to_string()]);
        assert!(kept
            .left_out
            .iter()
            .any(|said| said.contains("More than 2")));
        // Exactly the bound is kept, one byte over is not.
        let (_dir, tmp, data) = run_with(&[("a.txt", b"1234"), ("b.txt", b"1234")]);
        let kept = keep_within(&tmp, data.path(), 10, 8);
        assert_eq!(kept.copied.len(), 2, "{:?}", kept.left_out);
        let (_dir, tmp, data) = run_with(&[("a.txt", b"1234"), ("b.txt", b"12345")]);
        let kept = keep_within(&tmp, data.path(), 10, 8);
        assert_eq!(kept.copied, vec!["a.txt".to_string()]);
        assert!(kept.left_out.iter().any(|said| said.contains("b.txt")));
        // The public bounds are the documented ones.
        assert_eq!((MAX_KEPT_FILES, MAX_KEPT_TOTAL), (200, 128 * 1024 * 1024));
    }

    #[test]
    fn a_copy_never_replaces_a_file_already_there() {
        let (_dir, tmp, data) = run_with(&[("call_1.txt", b"new\n")]);
        let folder = data
            .path()
            .join("code-cli")
            .join("outputs")
            .join("sr-jcab12");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("call_1.txt"), b"old\n").unwrap();
        let kept = keep(&tmp, data.path());
        assert!(kept.copied.is_empty());
        assert!(kept.folder.is_none());
        assert_eq!(kept.left_out.len(), 1, "{:?}", kept.left_out);
        assert_eq!(std::fs::read(folder.join("call_1.txt")).unwrap(), b"old\n");
    }

    #[test]
    fn the_older_runs_copies_are_trimmed_to_the_last_few() {
        let data = tempfile::tempdir().unwrap();
        let outputs = data.path().join("code-cli").join(KEPT_DIR);
        for index in 0..KEPT_RUNS + 5 {
            std::fs::create_dir_all(outputs.join(format!("sr-jc{index:04}"))).unwrap();
            // Made one after the other, each older than the next.
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // A folder the app did not make is never touched.
        std::fs::create_dir_all(outputs.join("mine")).unwrap();
        let (_dir, tmp, _) = run_with(&[("call_1.txt", b"x\n")]);
        let kept = keep(&tmp, data.path());
        assert_eq!(kept.copied.len(), 1);
        let left: Vec<String> = std::fs::read_dir(&outputs)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("sr-jc"))
            .collect();
        // KEPT_RUNS - 1 old ones and the new one.
        assert_eq!(left.len(), KEPT_RUNS, "{left:?}");
        assert!(!left.contains(&"sr-jc0000".to_string()));
        assert!(left.contains(&format!("sr-jc{:04}", KEPT_RUNS + 4)));
        assert!(outputs.join("mine").exists());
    }

    #[test]
    fn a_folder_full_of_names_the_runtime_never_gives_says_a_few_and_counts_the_rest() {
        let names: Vec<String> = (0..60).map(|index| format!("f{index:02}.sh")).collect();
        let files: Vec<(&str, &[u8])> = names
            .iter()
            .map(|name| (name.as_str(), &b"x"[..]))
            .collect();
        let (_dir, tmp, data) = run_with(&files);
        let kept = keep(&tmp, data.path());
        assert!(kept.copied.is_empty());
        // MAX_SAID sentences, then one that counts the other forty.
        assert_eq!(kept.left_out.len(), MAX_SAID + 1, "{:?}", kept.left_out);
        assert_eq!(
            kept.left_out.last().map(String::as_str),
            Some("40 more entries were left out.")
        );
        // Exactly the bound says everything, nothing is counted.
        let few: Vec<(&str, &[u8])> = names
            .iter()
            .take(MAX_SAID)
            .map(|name| (name.as_str(), &b"x"[..]))
            .collect();
        let (_dir, tmp, data) = run_with(&few);
        let kept = keep(&tmp, data.path());
        assert_eq!(kept.left_out.len(), MAX_SAID, "{:?}", kept.left_out);
        assert!(!kept
            .left_out
            .iter()
            .any(|said| said.contains("more entries")));
    }

    #[cfg(unix)]
    #[test]
    fn a_sparse_file_of_any_size_is_left_out_said_and_never_copied() {
        let (_dir, tmp, data) = run_with(&[("small.txt", b"s\n")]);
        let huge = std::fs::File::create(tmp.join(RESULTS_DIR).join("huge.txt")).unwrap();
        // A terabyte that costs no disk: reading it to find it too large is
        // what the size asked first avoids.
        huge.set_len(1 << 40).unwrap();
        let kept = keep(&tmp, data.path());
        assert_eq!(kept.copied, vec!["small.txt".to_string()]);
        assert!(kept.left_out.iter().any(|said| said.contains("huge.txt")));
    }

    #[test]
    fn the_names_windows_keeps_for_devices_are_never_a_kept_output_there() {
        for device in [
            "CON", "con", "Prn", "AUX", "nul", "COM1", "lpt9", "NUL.x", "con.log",
        ] {
            assert!(is_device_name(device), "{device}");
        }
        for plain in [
            "", "console", "COM", "COM10", "COM0x", "a", "call_1", "xcon", "con_1",
        ] {
            assert!(!is_device_name(plain), "{plain}");
        }
        // Where the names are real files it changes nothing; under Windows
        // the device's is refused whatever its extension.
        assert_eq!(is_output_name("CON.txt"), !cfg!(windows));
        assert_eq!(is_output_name("nul.log.txt"), !cfg!(windows));
        assert!(is_output_name("console.txt"));
    }
}
