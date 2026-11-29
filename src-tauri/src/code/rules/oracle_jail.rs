//! The oracle's confinement on Linux (ADR-0126, ninth addendum): what
//! `bwrap` (bubblewrap) is told so that a generated line can execute only
//! bash, the shims and the oracle's real wrappers.
//!
//! - **Folders of programs** ([`PROGRAM_FOLDERS`]): each one that is a
//!   real folder here (a link, `/bin` on a merged `/usr`, is covered
//!   through its target) is covered by a tree of the same names, each a
//!   link to the tripwire. Running `/usr/bin/id`, or `id` through
//!   `command -p`, runs the tripwire: it writes the path and the arguments
//!   it was run with to the world's `trips` folder, writes nothing else,
//!   and fails with 127 as a missing program does. The oracle reads every
//!   trip after the run, whatever the line did to bash's error output.
//! - **What the oracle keeps** (bash, `sh`, `env`, `nice`, `nohup`) is
//!   bound back over an empty file of its name in that tree.
//! - **Folders hidden whole** ([`HIDDEN_FOLDERS`]): an empty folder bound
//!   read-only over them, never over a folder that holds the world or a
//!   program kept. Not a tmpfs, which a line could write: a write there
//!   would vanish with the sandbox, unseen by the snapshot (eighth audit,
//!   J2). `/dev` is a tmpfs of bubblewrap's: `/dev/shm` gets the same
//!   empty folder and `/dev` is remounted read-only (writing to a device
//!   such as `/dev/null` is not a write to the folder). The world's folder
//!   is the only place a line can write.
//!
//! Not covered: a program under a library folder (`/usr/lib/...`), which
//! bash needs and which stays readable, runs if a line names its path;
//! only its writes are seen there.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The folders a Linux system keeps its programs in.
pub(super) const PROGRAM_FOLDERS: &[&str] = &[
    "/bin",
    "/sbin",
    "/usr/bin",
    "/usr/sbin",
    "/usr/local/bin",
    "/usr/local/sbin",
    "/usr/games",
    "/usr/local/games",
];

/// Folders of other programs, hidden whole: bash needs none of them.
pub(super) const HIDDEN_FOLDERS: &[&str] = &[
    "/opt",
    "/snap",
    "/usr/libexec",
    "/usr/local/libexec",
    "/usr/lib/git-core",
    "/home",
    "/root",
];

/// The tripwire every name of a program folder links to.
pub(super) fn tripwire_script(trips: &Path) -> String {
    format!(
        "#!/bin/bash\nprintf '%s\\0' \"$0\" \"$@\" > \"{}/trip.$$.$RANDOM\"\necho \"tripwire: $0\" >&2\nexit 127\n",
        trips.display()
    )
}

/// What `bwrap` mounts, folder by folder.
#[derive(Debug, Default)]
pub(super) struct Plan {
    /// A tree of tripwires, and the program folder it covers.
    pub masks: Vec<(PathBuf, PathBuf)>,
    /// A program kept, and where it is bound back in a covered folder.
    pub kept: Vec<(PathBuf, PathBuf)>,
    /// Folders under the empty folder, read-only.
    pub hidden: Vec<PathBuf>,
    /// The empty folder (in the jail, read-only to a line).
    pub empty: PathBuf,
}

/// Where `path` is seen once its folder's links are resolved (the file
/// itself is not: `/bin/sh` is `/usr/bin/sh` on a merged `/usr`, not
/// `dash`).
fn place(path: &Path) -> Option<PathBuf> {
    let folder = path.parent()?.canonicalize().ok()?;
    Some(folder.join(path.file_name()?))
}

/// Builds the trees in `jail` (which holds `tripwire`) and the plan:
/// `folders` covered, `keep` bound back, `hide` hidden, never a folder
/// holding one of `spare` (the world, the jail) or a program kept.
pub(super) fn plan(
    jail: &Path,
    folders: &[PathBuf],
    keep: &[PathBuf],
    hide: &[PathBuf],
    spare: &[PathBuf],
) -> Plan {
    let tripwire = jail.join("tripwire");
    let mut plan = Plan {
        empty: jail.join("empty"),
        ..Plan::default()
    };
    std::fs::create_dir_all(&plan.empty).unwrap();
    // The programs kept: their real file, and where they are seen.
    let mut kept: Vec<(PathBuf, PathBuf)> = Vec::new();
    for program in keep {
        let (Ok(real), Some(seen)) = (program.canonicalize(), place(program)) else {
            continue;
        };
        if !kept.iter().any(|(_, at)| *at == seen) {
            kept.push((real, seen));
        }
    }
    for folder in folders {
        let Ok(meta) = std::fs::symlink_metadata(folder) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let Ok(folder) = folder.canonicalize() else {
            continue;
        };
        if plan.masks.iter().any(|(_, covered)| *covered == folder) {
            continue;
        }
        let tree = jail.join(plan.masks.len().to_string());
        std::fs::create_dir_all(&tree).unwrap();
        for entry in std::fs::read_dir(&folder).unwrap().flatten() {
            let name = entry.file_name();
            let at = tree.join(&name);
            if kept.iter().any(|(_, seen)| *seen == folder.join(&name)) {
                std::fs::write(&at, "").unwrap();
            } else {
                std::os::unix::fs::symlink(&tripwire, &at).unwrap();
            }
        }
        plan.masks.push((tree, folder));
    }
    for (real, seen) in &kept {
        if plan
            .masks
            .iter()
            .any(|(_, covered)| seen.parent() == Some(covered.as_path()))
        {
            plan.kept.push((real.clone(), seen.clone()));
        }
    }
    for folder in hide {
        let Ok(folder) = folder.canonicalize() else {
            continue;
        };
        let holds = |path: &Path| path.starts_with(&folder);
        if !folder.is_dir()
            || spare.iter().any(|path| holds(path))
            || kept.iter().any(|(real, seen)| holds(real) || holds(seen))
            || plan.masks.iter().any(|(_, covered)| holds(covered))
        {
            continue;
        }
        plan.hidden.push(folder);
    }
    plan
}

/// What runs first in a line's process space on Linux (lot X1): the line's
/// bash (`"$@"`), then a wait until every other process of the space has
/// ended (a process substitution, a job the line left), then the line's
/// status. `bwrap` ends the space with its first process: without the
/// wait, `ls` in `cat <(ls src)` was killed before it ran whenever bash
/// returned first (2026-11-28, bash 5.2 on Debian 12), where macOS waits
/// for it on the error output it holds. Builtins only, every program
/// folder being a tripwire; pid 1 is `bwrap`'s own.
///
/// Between two looks it pauses 50 ms (second pass, B8): a `read` with a
/// timeout on a pipe that never delivers (`9<> <(:)`, opened once, after
/// the line, so nothing of the line holds it), where a loop with no pause
/// burnt a whole core until the line's stall. And it stops on its own
/// after 30 s (`SECONDS`, a builtin clock, so a pause that cannot pause
/// shortens nothing: past the oracle's own stall of 20 s), exit 124.
pub(super) const WAIT_FOR_THE_SPACE: &str = r#""$@"; s=$?
exec 9<> <(:)
SECONDS=0
while :; do
  alive=
  for d in /proc/[0-9]*; do
    p=${d#/proc/}
    if [ "$p" = 1 ] || [ "$p" = "$$" ]; then continue; fi
    IFS= read -r st < "$d/stat" 2>/dev/null || continue
    st=${st##*)}
    st=${st# }
    case $st in Z*) continue;; esac
    alive=1
    break
  done
  [ -z "$alive" ] && exit $s
  [ "$SECONDS" -ge 30 ] && exit 124
  read -r -t 0.05 -u 9 _
done"#;

/// The arguments of `bwrap` for a world: the system read-only, the
/// program folders covered, the kept programs bound back, the hidden
/// folders emptied, `/dev` read-only, the world's folder the only one
/// writable, no network, a process space of its own.
pub(super) fn bwrap_args(plan: &Plan, root: &Path, project: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]
        .iter()
        .map(OsString::from)
        .collect();
    args.extend([
        "--ro-bind".into(),
        plan.empty.clone().into(),
        "/dev/shm".into(),
    ]);
    for (tree, folder) in &plan.masks {
        args.extend(["--ro-bind".into(), tree.into(), folder.into()]);
    }
    for (real, seen) in &plan.kept {
        args.extend(["--ro-bind".into(), real.into(), seen.into()]);
    }
    for folder in &plan.hidden {
        args.extend(["--ro-bind".into(), plan.empty.clone().into(), folder.into()]);
    }
    args.extend(["--remount-ro".into(), "/dev".into()]);
    args.extend(["--bind".into(), root.into(), root.into()]);
    args.extend(
        ["--unshare-all", "--die-with-parent", "--chdir"]
            .iter()
            .map(OsString::from),
    );
    args.push(project.into());
    args.push("--".into());
    args
}

#[test]
fn the_jail_covers_every_program_folder_and_binds_back_the_kept_ones() {
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().canonicalize().unwrap();
    let usr_bin = fake.join("usr/bin");
    std::fs::create_dir_all(&usr_bin).unwrap();
    for name in ["id", "ls", "bash", "env", "dash"] {
        std::fs::write(usr_bin.join(name), "").unwrap();
    }
    std::os::unix::fs::symlink("dash", usr_bin.join("sh")).unwrap();
    // A merged `/usr`: `/bin` is a link to `usr/bin`.
    std::os::unix::fs::symlink("usr/bin", fake.join("bin")).unwrap();
    for folder in ["opt/tool", "home/world", "jail"] {
        std::fs::create_dir_all(fake.join(folder)).unwrap();
    }
    let jail = fake.join("jail");
    std::fs::write(jail.join("tripwire"), "").unwrap();
    let world = fake.join("home/world");
    let plan = plan(
        &jail,
        &[fake.join("bin"), usr_bin.clone(), fake.join("usr/sbin")],
        &[
            fake.join("bin/bash"),
            usr_bin.join("env"),
            fake.join("bin/sh"),
        ],
        &[fake.join("opt"), fake.join("home"), fake.join("none")],
        &[world.clone(), jail.clone()],
    );
    // One tree, over the real folder; the link and the missing folder
    // are not covered twice nor at all.
    let tree = jail.join("0");
    assert_eq!(plan.masks, vec![(tree.clone(), usr_bin.clone())]);
    for name in ["id", "ls", "dash"] {
        assert_eq!(
            std::fs::read_link(tree.join(name)).unwrap(),
            jail.join("tripwire"),
            "{name} must run the tripwire"
        );
    }
    for name in ["bash", "env", "sh"] {
        let meta = std::fs::symlink_metadata(tree.join(name)).unwrap();
        assert!(meta.is_file(), "{name} is kept: an empty file to bind over");
    }
    // The kept programs bound back where they are seen; `sh` is the shell
    // it names, seen as `sh`.
    for (real, seen) in [
        (usr_bin.join("bash"), usr_bin.join("bash")),
        (usr_bin.join("env"), usr_bin.join("env")),
        (usr_bin.join("dash"), usr_bin.join("sh")),
    ] {
        assert!(
            plan.kept.contains(&(real.clone(), seen.clone())),
            "{} at {}: {:?}",
            real.display(),
            seen.display(),
            plan.kept
        );
    }
    // A folder holding the world is never hidden.
    assert_eq!(plan.hidden, vec![fake.join("opt")]);
    let args: Vec<String> = bwrap_args(&plan, &world, &world.join("project"))
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let at = |words: &[&str]| {
        args.windows(words.len())
            .position(|w| w.iter().zip(words).all(|(a, b)| a == b))
            .unwrap_or_else(|| panic!("{words:?} not in {args:?}"))
    };
    let tree_s = tree.display().to_string();
    let usr_bin_s = usr_bin.display().to_string();
    let bash_s = usr_bin.join("bash").display().to_string();
    let opt_s = fake.join("opt").display().to_string();
    let world_s = world.display().to_string();
    assert_eq!(at(&["--ro-bind", "/", "/"]), 0);
    let mask = at(&["--ro-bind", &tree_s, &usr_bin_s]);
    let kept = at(&["--ro-bind", &bash_s, &bash_s]);
    let empty_s = jail.join("empty").display().to_string();
    let hidden = at(&["--ro-bind", &empty_s, &opt_s]);
    let world_at = at(&["--bind", &world_s, &world_s]);
    assert!(
        mask < kept && kept < hidden && hidden < world_at,
        "{args:?}"
    );
    at(&["--unshare-all"]);
    assert_eq!(args.last().map(String::as_str), Some("--"));
}

/// Nothing but the world's folder is writable under the jail: no tmpfs, a
/// hidden folder is an empty folder bound read-only, `/dev/shm` too, and
/// `/dev` is remounted read-only (eighth audit, J2).
#[test]
fn nothing_but_the_world_is_writable_in_the_jail() {
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().canonicalize().unwrap();
    for folder in ["usr/bin", "opt/tool", "home/x", "root", "jail", "world"] {
        std::fs::create_dir_all(fake.join(folder)).unwrap();
    }
    std::fs::write(fake.join("usr/bin/bash"), "").unwrap();
    let jail = fake.join("jail");
    let world = fake.join("world");
    let hide: Vec<PathBuf> = ["opt", "home", "root"]
        .iter()
        .map(|f| fake.join(f))
        .collect();
    let plan = plan(
        &jail,
        &[fake.join("usr/bin")],
        &[fake.join("usr/bin/bash")],
        &hide,
        &[world.clone(), jail.clone()],
    );
    assert_eq!(plan.hidden, hide);
    assert_eq!(
        std::fs::read_dir(&plan.empty).unwrap().count(),
        0,
        "the empty folder is empty"
    );
    let args: Vec<String> = bwrap_args(&plan, &world, &world.join("project"))
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // Each operation with its operands, as bubblewrap reads them.
    let mut ops: Vec<(String, Vec<String>)> = Vec::new();
    let mut i = 0;
    while i < args.len() && args[i] != "--" {
        let arity = match args[i].as_str() {
            "--ro-bind" | "--bind" | "--dev-bind" | "--symlink" => 2,
            "--dev" | "--proc" | "--tmpfs" | "--remount-ro" | "--chdir" | "--dir" => 1,
            "--unshare-all" | "--die-with-parent" => 0,
            other => panic!("an operation this test does not know: {other}"),
        };
        ops.push((args[i].clone(), args[i + 1..i + 1 + arity].to_vec()));
        i += 1 + arity;
    }
    let empty = plan.empty.display().to_string();
    let world_s = world.display().to_string();
    for (op, operands) in &ops {
        match op.as_str() {
            "--tmpfs" | "--dev-bind" => panic!("{op} {operands:?} is writable"),
            "--bind" => assert_eq!(operands, &vec![world_s.clone(), world_s.clone()]),
            _ => {}
        }
    }
    let has = |op: &str, operands: &[&str]| {
        ops.iter()
            .position(|(o, x)| o == op && x.iter().map(String::as_str).eq(operands.iter().copied()))
    };
    for folder in &hide {
        let folder = folder.display().to_string();
        assert!(
            has("--ro-bind", &[&empty, &folder]).is_some(),
            "{folder} hidden read-only: {ops:?}"
        );
    }
    let dev = has("--dev", &["/dev"]).expect("a /dev of its own");
    let shm = has("--ro-bind", &[&empty, "/dev/shm"]).expect("/dev/shm read-only");
    let remount = has("--remount-ro", &["/dev"]).expect("/dev remounted read-only");
    assert!(dev < shm && shm < remount, "{ops:?}");
}
