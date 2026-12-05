//! The person's dependency folders, lent to the checks read-only (lot
//! C7.3/C7.4, pass 2).
//!
//! A project's `node_modules/`, `.venv/` or `venv/` is what its tests need,
//! and what the capture leaves out. The builder's jail denies writing them
//! for the whole run (`headless::cli_sandbox_profile`), and their print
//! (every entry's path, kind, size, modification time and link target,
//! bounded) is taken when the checks are adopted and taken again at the
//! control: a print that differs fails the task. Only then may a run of the
//! checks read them: the project's `node_modules` linked into the export
//! (vitest, jest, a dependency the check imports), the project's venv as the
//! interpreter.
//!
//! Anything that cannot be printed (a folder past the bound, a link that
//! points back into the person's folder, which the builder could write) is
//! printed as unprintable: the control then cannot match it, and the checks
//! that would need it are not verifiable.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sha2::Digest as _;

/// The dependency folders, at the top of the person's folder. A closed list.
pub const DEP_DIRS: &[&str] = &["node_modules", ".venv", "venv"];

/// The most entries one dependency folder is printed over.
const MAX_ENTRIES: usize = 500_000;

/// The print of each dependency folder present: `(name, print)`, sorted.
#[must_use]
pub fn print(folder: &Path) -> Vec<(String, String)> {
    print_lent(folder, &[])
}

/// The folders the builder (or a run of the checks) can write, canonical:
/// the person's folder, `writable` (the runs' folder), the jails' own temp
/// folders. A link of a lent folder must never resolve into one of them,
/// but inside the lent folder itself.
fn writable_roots(folder_real: &Path, writable: &[&Path]) -> Vec<PathBuf> {
    let temp = std::env::temp_dir();
    let temp = temp.canonicalize().unwrap_or(temp);
    let mut roots = vec![
        folder_real.to_path_buf(),
        temp.join("sr-jail"),
        temp.join("sr-jcli"),
    ];
    roots.extend(
        writable
            .iter()
            .map(|root| root.canonicalize().unwrap_or_else(|_| root.to_path_buf())),
    );
    roots
}

/// [`print`], `writable` naming more folders the builder can write (the
/// runs' folder): what adoption and the control both print with.
#[must_use]
pub fn print_lent(folder: &Path, writable: &[&Path]) -> Vec<(String, String)> {
    let folder_real = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    let roots = writable_roots(&folder_real, writable);
    // One set, computed once, for the print and for the builder's jail
    // (`sandbox_profile::dependency_folders_read_only`): a workspace package
    // is lent only if it is read-only there too.
    let workspace: BTreeSet<PathBuf> = workspace_targets(folder).into_iter().collect();
    let mut out = Vec::new();
    for name in DEP_DIRS {
        let path = folder.join(name);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        out.push((
            (*name).to_string(),
            print_one(&path, &meta, &roots, &workspace),
        ));
    }
    // Sorted as the manifest keeps them: a print is compared whole.
    out.sort();
    out
}

/// The most bytes of a workspace package's files hashed by content: past
/// it, the folder is unprintable.
const MAX_WORKSPACE_BYTES: u64 = 64 * 1024 * 1024;

fn print_one(
    path: &Path,
    meta: &std::fs::Metadata,
    writable: &[PathBuf],
    workspace: &BTreeSet<PathBuf>,
) -> String {
    let in_writable = |real: &Path| writable.iter().any(|root| real.starts_with(root));
    let root = if meta.file_type().is_symlink() {
        // A link the builder could not write through: outside every folder
        // it writes.
        match path.canonicalize() {
            Ok(real) if !in_writable(&real) && real.is_dir() => real,
            _ => {
                return "unprintable: a link into a folder the builder writes, or to nothing".into()
            }
        }
    } else if meta.is_dir() {
        match path.canonicalize() {
            Ok(real) => real,
            Err(_) => return "unprintable: cannot be resolved".into(),
        }
    } else {
        return "unprintable: not a folder".into();
    };
    let mut hasher = sha2::Sha256::new();
    hasher.update(root.to_string_lossy().as_bytes());
    hasher.update(b"\n");
    let mut count = 0usize;
    // What a link may point into: the lent folder itself, and the pnpm
    // workspace's packages its top-level links name (pass 3, N6), each
    // printed whole and read-only for the builder (`workspace_targets`).
    let mut allowed: Vec<PathBuf> = vec![root.clone()];
    let mut hashed: u64 = 0;
    let mut stack = vec![(root.clone(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return format!("unprintable: {} cannot be read", dir.display());
        };
        let mut names: Vec<(String, PathBuf)> = entries
            .filter_map(Result::ok)
            .map(|entry| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    entry.path(),
                )
            })
            .collect();
        names.sort();
        for (name, entry) in names {
            count += 1;
            if count > MAX_ENTRIES {
                return "unprintable: too many files".into();
            }
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(meta) = std::fs::symlink_metadata(&entry) else {
                return format!("unprintable: {relative} cannot be read");
            };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_nanos());
            let kind = if meta.file_type().is_symlink() {
                let target = std::fs::read_link(&entry)
                    .map(|target| target.to_string_lossy().into_owned())
                    .unwrap_or_default();
                // Wherever it is: inside this lent folder (pnpm's `.pnpm`),
                // or outside every folder the builder writes. A link to
                // nothing, or into the project, the runs or a jail's temp
                // folder, makes the whole folder unlendable.
                match entry.canonicalize() {
                    Ok(real)
                        if allowed.iter().any(|dir| real.starts_with(dir))
                            || !in_writable(&real) => {}
                    // A package of the workspace set (`workspace_targets`, the
                    // same set the builder's jail makes read-only), wherever
                    // pnpm links it from; any other link into the folder,
                    // one past that walk's bound included, makes the folder
                    // unprintable.
                    Ok(real) if workspace.contains(&real) => {
                        allowed.push(real.clone());
                        stack.push((real, format!("workspace:{relative}")));
                    }
                    Ok(_) => {
                        return format!(
                            "unprintable: {relative} links into a folder the builder writes"
                        )
                    }
                    Err(_) => return format!("unprintable: {relative} links to nothing"),
                }
                format!("l {target}")
            } else if meta.is_dir() {
                stack.push((entry.clone(), relative.clone()));
                "d".to_string()
            } else if prefix.starts_with("workspace:") {
                // A workspace package is the project's code: its files by
                // their content, bounded.
                hashed += meta.len();
                if hashed > MAX_WORKSPACE_BYTES {
                    return "unprintable: a workspace package too large to print".into();
                }
                match content_print(&entry, &meta) {
                    Ok(print) => format!("f {} {print}", meta.len()),
                    Err(why) => return format!("unprintable: {relative} {why}"),
                }
            } else {
                format!("f {}", meta.len())
            };
            hasher.update(format!("{relative}\0{kind}\0{mtime}\n").as_bytes());
        }
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether `meta` is a regular file's: the only kind a workspace package's
/// print reads (a FIFO or a device would be read without end).
fn is_regular(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_file()
}

/// The sha256 of the regular file `path`, `stat`ed as `meta`: opened
/// without following a link and without blocking, its open descriptor
/// `fstat`ed (a regular file, the same inode, the same size), at most its
/// size read. Anything else (another kind, a change between the two, a
/// short read, an error) is why it cannot be printed.
fn content_print(path: &Path, meta: &std::fs::Metadata) -> Result<String, &'static str> {
    use std::io::Read as _;
    if !is_regular(meta) {
        return Err("is not a regular file");
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|_| "cannot be opened")?;
    let opened = file.metadata().map_err(|_| "cannot be read")?;
    #[cfg(unix)]
    let same_file = {
        use std::os::unix::fs::MetadataExt as _;
        opened.ino() == meta.ino() && opened.dev() == meta.dev()
    };
    #[cfg(not(unix))]
    let same_file = true;
    if !is_regular(&opened) || !same_file || opened.len() != meta.len() {
        return Err("changed while it was printed");
    }
    let mut bytes = Vec::new();
    file.take(meta.len())
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot be read")?;
    if bytes.len() as u64 != meta.len() {
        return Err("changed while it was printed");
    }
    Ok(super::store::sha256_hex(&bytes))
}

/// Whether `real` (inside the person's folder `folder_real`) is a package
/// of a pnpm workspace: a folder with its `package.json`, outside every
/// `node_modules` and every hidden folder.
fn workspace_package(folder_real: &Path, real: &Path) -> bool {
    let Ok(inside) = real.strip_prefix(folder_real) else {
        return false;
    };
    !inside.as_os_str().is_empty()
        && inside.components().all(|part| {
            let part = part.as_os_str().to_string_lossy();
            part != "node_modules" && !part.starts_with('.')
        })
        && real.join("package.json").is_file()
}

/// The pnpm workspace's packages the project's `node_modules` links to at
/// its top (`node_modules/<name>`, `node_modules/@scope/<name>`): lent with
/// it, so read-only for the builder's jail like the dependency folders
/// themselves (pass 3, N6).
#[must_use]
pub fn workspace_targets(folder: &Path) -> Vec<PathBuf> {
    let Ok(folder_real) = folder.canonicalize() else {
        return Vec::new();
    };
    // The links of one `node_modules` folder, at its top and in its scopes.
    let links_of = |modules: &Path| -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut dirs = vec![modules.to_path_buf()];
        if let Ok(entries) = std::fs::read_dir(modules) {
            for entry in entries.filter_map(Result::ok) {
                if entry.file_name().to_string_lossy().starts_with('@')
                    && entry.file_type().is_ok_and(|kind| kind.is_dir())
                {
                    dirs.push(entry.path());
                }
            }
        }
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.filter_map(Result::ok) {
                if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
                    if let Ok(real) = entry.path().canonicalize() {
                        if real.is_dir() && workspace_package(&folder_real, &real) {
                            out.push(real);
                        }
                    }
                }
            }
        }
        out
    };
    // pnpm links a workspace's packages from the top of `node_modules`,
    // from `.pnpm/node_modules` (its hoisting), and from each package's
    // own `node_modules`: followed to a bound.
    let modules = folder_real.join("node_modules");
    let mut out = BTreeSet::new();
    let mut frontier = vec![modules.clone(), modules.join(".pnpm/node_modules")];
    for _ in 0..8 {
        let mut next = Vec::new();
        for place in &frontier {
            for package in links_of(place) {
                if out.insert(package.clone()) {
                    next.push(package.join("node_modules"));
                }
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    out.into_iter().collect()
}

/// Whether `name` was printed, and printable, in `prints`.
#[must_use]
pub fn lent(prints: &[(String, String)], name: &str) -> bool {
    prints
        .iter()
        .any(|(dir, print)| dir == name && !print.starts_with("unprintable"))
}

/// The packages at the top of a lent `node_modules` (`name`,
/// `@scope/name`): what a check may import besides the runner.
#[must_use]
pub fn node_packages(folder: &Path, prints: &[(String, String)]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if !lent(prints, "node_modules") {
        return out;
    }
    let Ok(entries) = std::fs::read_dir(folder.join("node_modules")) else {
        return out;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if name.starts_with('@') {
            if let Ok(scoped) = std::fs::read_dir(entry.path()) {
                for inner in scoped.filter_map(Result::ok) {
                    out.insert(format!("{name}/{}", inner.file_name().to_string_lossy()));
                }
            }
        } else {
            out.insert(name);
        }
    }
    out
}

/// The project's venv interpreter, when its venv is lent: its `bin/python3`
/// (or `bin/python`), started by its path so that the venv is its prefix.
#[must_use]
pub fn venv_python(folder: &Path, prints: &[(String, String)]) -> Option<PathBuf> {
    for dir in [".venv", "venv"] {
        if !lent(prints, dir) {
            continue;
        }
        for name in ["python3", "python"] {
            let python = folder.join(dir).join("bin").join(name);
            if python.exists() {
                return Some(python);
            }
        }
    }
    None
}

/// The entry script of the runner `package` (vitest, jest) in a lent
/// `node_modules`, from its own `package.json` (`bin`), canonical, never
/// outside the package's folder.
#[must_use]
pub fn node_runner(folder: &Path, prints: &[(String, String)], package: &str) -> Option<PathBuf> {
    if !lent(prints, "node_modules") {
        return None;
    }
    let dir = folder.join("node_modules").join(package);
    let real_dir = dir.canonicalize().ok()?;
    let manifest = std::fs::read_to_string(real_dir.join("package.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&manifest).ok()?;
    let bin = value.get("bin")?;
    let relative = match bin {
        serde_json::Value::String(path) => path.clone(),
        serde_json::Value::Object(map) => map.get(package)?.as_str()?.to_string(),
        _ => return None,
    };
    let entry = real_dir.join(relative).canonicalize().ok()?;
    // Never a runner whose files the builder could write: inside the
    // project but outside its lent node_modules.
    let folder_real = folder.canonicalize().ok()?;
    let modules_real = folder.join("node_modules").canonicalize().ok()?;
    let writable = |path: &Path| path.starts_with(&folder_real) && !path.starts_with(&modules_real);
    if writable(&real_dir) || writable(&entry) {
        return None;
    }
    entry.starts_with(&real_dir).then_some(entry)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_dependency_folder_is_printed_and_any_change_shows() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        assert!(print(&folder).is_empty());
        std::fs::create_dir_all(folder.join("node_modules/left-pad")).unwrap();
        std::fs::write(folder.join("node_modules/left-pad/index.js"), "x").unwrap();
        let first = print(&folder);
        assert_eq!(first.len(), 1);
        // Several folders: in the manifest's order (sorted), whatever the
        // closed list's.
        std::fs::create_dir_all(folder.join(".venv")).unwrap();
        let both = print(&folder);
        assert_eq!(both[0].0, ".venv");
        assert_eq!(both[1].0, "node_modules");
        std::fs::remove_dir_all(folder.join(".venv")).unwrap();
        assert!(lent(&first, "node_modules"));
        assert_eq!(print(&folder), first, "a print is stable");
        std::fs::write(folder.join("node_modules/left-pad/index.js"), "xy").unwrap();
        assert_ne!(print(&folder), first, "a size changed");
        let second = print(&folder);
        std::fs::write(folder.join("node_modules/added.js"), "").unwrap();
        assert_ne!(print(&folder), second, "a file added");
        assert_eq!(
            node_packages(&folder, &print(&folder)),
            ["added.js".to_string(), "left-pad".to_string()].into()
        );
    }

    /// A link anywhere in a lent folder: inside it (pnpm), or outside every
    /// folder the builder writes; a link into the project, the runs, or to
    /// nothing, and the folder is not lent.
    #[cfg(unix)]
    #[test]
    fn links_inside_a_lent_folder_are_held_to_where_they_resolve() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let folder = base.join("project");
        // A real pnpm layout: the package under `.pnpm`, linked from the top.
        let store = folder.join("node_modules/.pnpm/vitest@4.1.11/node_modules/vitest");
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(
            store.join("package.json"),
            "{\"name\": \"vitest\", \"bin\": {\"vitest\": \"./vitest.mjs\"}}",
        )
        .unwrap();
        std::fs::write(store.join("vitest.mjs"), "").unwrap();
        std::os::unix::fs::symlink(
            ".pnpm/vitest@4.1.11/node_modules/vitest",
            folder.join("node_modules/vitest"),
        )
        .unwrap();
        std::fs::create_dir_all(folder.join("node_modules/.bin")).unwrap();
        std::os::unix::fs::symlink(
            "../vitest/vitest.mjs",
            folder.join("node_modules/.bin/vitest"),
        )
        .unwrap();
        let prints = print(&folder);
        assert!(lent(&prints, "node_modules"), "{prints:?}");
        assert!(node_runner(&folder, &prints, "vitest").is_some());
        // `.bin/vitest` pointing at a file of the project: not lent.
        std::fs::write(folder.join("cheat.mjs"), "").unwrap();
        std::fs::remove_file(folder.join("node_modules/.bin/vitest")).unwrap();
        std::os::unix::fs::symlink("../../cheat.mjs", folder.join("node_modules/.bin/vitest"))
            .unwrap();
        let prints = print(&folder);
        assert!(!lent(&prints, "node_modules"), "{prints:?}");
        assert!(node_runner(&folder, &prints, "vitest").is_none());
        // Into the runs' folder, or to nothing: not lent either.
        let runs = base.join("runs");
        std::fs::create_dir_all(&runs).unwrap();
        std::fs::write(runs.join("x.js"), "").unwrap();
        std::fs::remove_file(folder.join("node_modules/.bin/vitest")).unwrap();
        std::os::unix::fs::symlink(runs.join("x.js"), folder.join("node_modules/.bin/vitest"))
            .unwrap();
        assert!(
            lent(&print(&folder), "node_modules"),
            "the runs are writable only when named"
        );
        assert!(!lent(&print_lent(&folder, &[&runs]), "node_modules"));
        std::fs::remove_file(folder.join("node_modules/.bin/vitest")).unwrap();
        std::os::unix::fs::symlink(base.join("gone"), folder.join("node_modules/.bin/vitest"))
            .unwrap();
        assert!(!lent(&print(&folder), "node_modules"));
        // A package whose real folder is the project's own: a pnpm
        // workspace's package (pass 3, N6), lent with its print and
        // read-only for the builder (`workspace_targets`); never a runner.
        std::fs::remove_file(folder.join("node_modules/.bin/vitest")).unwrap();
        std::fs::remove_file(folder.join("node_modules/vitest")).unwrap();
        std::fs::create_dir_all(folder.join("tools/vitest")).unwrap();
        std::fs::write(
            folder.join("tools/vitest/package.json"),
            "{\"bin\": \"./v.mjs\"}",
        )
        .unwrap();
        std::fs::write(folder.join("tools/vitest/v.mjs"), "").unwrap();
        std::os::unix::fs::symlink("../tools/vitest", folder.join("node_modules/vitest")).unwrap();
        let prints = print(&folder);
        assert!(lent(&prints, "node_modules"), "{prints:?}");
        assert_eq!(
            workspace_targets(&folder),
            vec![folder.canonicalize().unwrap().join("tools/vitest")]
        );
        assert!(node_runner(&folder, &prints, "vitest").is_none());
        // Its content is in the print: a change there changes it.
        std::fs::write(folder.join("tools/vitest/v.mjs"), "changed").unwrap();
        assert_ne!(print(&folder), prints);
        // A link into the folder that is no package (no `package.json`):
        // never lent.
        std::fs::remove_file(folder.join("tools/vitest/package.json")).unwrap();
        assert!(!lent(&print(&folder), "node_modules"));
    }

    #[cfg(unix)]
    fn package(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("package.json"), "{\"name\": \"p\"}").unwrap();
        std::fs::write(dir.join("index.js"), "export const a = 1;\n").unwrap();
    }

    /// Pass 3, the review of N6: the print accepts a workspace package only
    /// if it is in the set the builder's jail makes read-only, one walk for
    /// both. A package past that walk's bound, or a folder that looks like a
    /// package linked from where the walk does not look, makes the folder
    /// unprintable; and a package's files are printed by their content.
    #[cfg(unix)]
    #[test]
    fn a_workspace_package_is_lent_only_if_the_builders_jail_holds_it_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap().join("project");
        // A chain p0 -> p1 -> ... -> p9, each linked from the previous one's
        // own node_modules: the walk follows 8 rounds.
        std::fs::create_dir_all(folder.join("node_modules")).unwrap();
        for at in 0..10 {
            package(&folder.join(format!("packages/p{at}")));
        }
        std::os::unix::fs::symlink(folder.join("packages/p0"), folder.join("node_modules/p0"))
            .unwrap();
        for at in 0..9 {
            let modules = folder.join(format!("packages/p{at}/node_modules"));
            std::fs::create_dir_all(&modules).unwrap();
            std::os::unix::fs::symlink(
                folder.join(format!("packages/p{}", at + 1)),
                modules.join(format!("p{}", at + 1)),
            )
            .unwrap();
        }
        let targets = workspace_targets(&folder);
        assert_eq!(targets.len(), 8, "{targets:?}");
        assert!(!targets.contains(&folder.join("packages/p8")));
        assert!(
            !lent(&print(&folder), "node_modules"),
            "{:?}",
            print(&folder)
        );
        // The jail's read-only list is that very set.
        #[cfg(target_os = "macos")]
        {
            let profile =
                crate::hermes_bridge::sandbox_profile::dependency_folders_read_only(&folder);
            assert!(
                profile.contains("packages/p7\"") && !profile.contains("packages/p8\""),
                "{profile}"
            );
        }
        // Within the bound: lent, every package read-only.
        std::fs::remove_file(folder.join("packages/p7/node_modules/p8")).unwrap();
        assert!(
            lent(&print(&folder), "node_modules"),
            "{:?}",
            print(&folder)
        );
        // A folder that looks like a package, linked from a place the walk
        // does not read: never lent.
        package(&folder.join("tools/fake"));
        let deep = folder.join("node_modules/.pnpm/x@1.0.0/node_modules");
        std::fs::create_dir_all(&deep).unwrap();
        std::os::unix::fs::symlink(folder.join("tools/fake"), deep.join("fake")).unwrap();
        assert!(!workspace_targets(&folder).contains(&folder.join("tools/fake")));
        assert!(
            !lent(&print(&folder), "node_modules"),
            "{:?}",
            print(&folder)
        );
        std::fs::remove_file(deep.join("fake")).unwrap();
        // A package's file changed with its size and date kept: the print
        // sees it (its content is hashed).
        let before = print(&folder);
        assert!(lent(&before, "node_modules"), "{before:?}");
        let file = folder.join("packages/p3/index.js");
        let mtime = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::fs::write(&file, "export const b = 1;\n").unwrap();
        let handle = std::fs::File::options().write(true).open(&file).unwrap();
        handle.set_modified(mtime).unwrap();
        drop(handle);
        assert_ne!(print(&folder), before);
        // A FIFO in a workspace package: never read (it would block), the
        // folder unprintable, promptly.
        let fifo = folder.join("packages/p2/pipe");
        let name = std::ffi::CString::new(fifo.as_os_str().to_string_lossy().as_bytes()).unwrap();
        // SAFETY: mkfifo(2) on a NUL-terminated path of the test's own folder.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let started = std::time::Instant::now();
        let prints = print(&folder);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert!(!lent(&prints, "node_modules"), "{prints:?}");
        assert!(prints[0].1.contains("is not a regular file"), "{prints:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_back_into_the_folder_is_unprintable() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap().join("project");
        std::fs::create_dir_all(folder.join("vendor")).unwrap();
        std::os::unix::fs::symlink(folder.join("vendor"), folder.join("node_modules")).unwrap();
        let prints = print(&folder);
        assert!(!lent(&prints, "node_modules"), "{prints:?}");
        assert!(node_packages(&folder, &prints).is_empty());
        // A link outside the folder (the builder cannot write through it).
        let outside = dir.path().canonicalize().unwrap().join("shared-modules");
        std::fs::create_dir_all(outside.join("pkg")).unwrap();
        std::fs::remove_file(folder.join("node_modules")).unwrap();
        std::os::unix::fs::symlink(&outside, folder.join("node_modules")).unwrap();
        assert!(lent(&print(&folder), "node_modules"));
    }
}
