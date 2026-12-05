//! The jail a team's adopted checks run in (lots C7.3 and C7.4): the CLI's
//! profile, one side of the separation at a time. Moved out of
//! `headless.rs` as is.

#[allow(unused_imports)]
use super::*;

/// Who a checks' jail is for (pass 3 of C7.3/C7.4, the separation).
#[derive(Clone, Copy, Debug)]
pub(crate) enum ChecksRole<'a> {
    /// A runner the project's code shares (Cargo, vitest, jest), or a
    /// test of the jail itself.
    Shared,
    /// The runner of separated checks: it reads its own folder (`mirror`:
    /// the checks and the `package.json` files on their way up), never
    /// anything of the project's tree, not even a name or a size (pass 4,
    /// D6), and never the project's own folder. It writes its pipe, never
    /// the project's.
    Runner {
        checks: &'a [String],
        mirror: &'a Path,
    },
    /// The project's own process: it writes only its own folder (`aux/p`)
    /// and its pipe, reads neither the checks nor the runner's folder, and
    /// signals no other process.
    Project { server: &'a Path, mirror: &'a Path },
}

/// The jail a team's adopted checks run in (lot C7.4): the CLI's profile
/// over `run_dir`, a disposable folder of the app's holding the exported
/// tree and the run's own temp folder `jail_tmp` (inside it), no loopback
/// port, and the data folder closed as for every jail (lot C4.1b), the
/// checks' store with it. `run_dir` must sit outside the data folder: the
/// profile's trailing denies would take it back.
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn checks_jail_profile(
    data_dir: &Path,
    run_dir: &Path,
    jail_tmp: &Path,
) -> Option<String> {
    checks_jail_profile_for(data_dir, run_dir, jail_tmp, ChecksRole::Shared)
}

/// [`checks_jail_profile`] for one side of the separation.
#[cfg(target_os = "macos")]
pub(crate) fn checks_jail_profile_for(
    data_dir: &Path,
    run_dir: &Path,
    jail_tmp: &Path,
    role: ChecksRole<'_>,
) -> Option<String> {
    use super::super::sandbox_profile::{sbpl_quote, sbpl_regex_escape};
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let hermes_home = code_hermes_home(data_dir);
    let mut profile = cli_sandbox_profile(
        &CliJail {
            home: &home,
            data_dir,
            hermes_home: &hermes_home,
            working_dir: run_dir,
            write_grant: true,
            jail_tmp,
            runtime_root: None,
        },
        &[],
        &[],
    );
    let run_dir = std::fs::canonicalize(run_dir).unwrap_or_else(|_| run_dir.to_path_buf());
    let tree = run_dir.join("tree");
    let aux = run_dir.join("aux");
    let quoted = |path: &Path| sbpl_quote(&path.to_string_lossy());
    // Pass 3 (N4): the CLI's profile reopens the runtime's state (its
    // cache, workspace, sessions, `state.db`) and the shared temp folders
    // after closing the data folder. A check, and the code it runs, write
    // only the run's own folder (`aux/`: its home, its temp folder, Cargo's
    // target), and Cargo's lock file in the tree; nothing else, the
    // runtime's state included. Last: the last matching rule wins.
    profile.push_str("\n;; A check writes only the run's own folder (C7.3/C7.4, pass 3).\n");
    profile.push_str(&format!(
        "(deny file-write* (require-not (subpath {})))\n",
        quoted(&aux)
    ));
    profile.push_str(
        "(allow file-write* (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/tty\"))\n",
    );
    // The exported tree, read-only (pass 2 of C7.3/C7.4): a check, and the
    // builder's code it runs, write only the run's own folders, never the
    // tree they are judged on. Cargo writes one file there, a crate's
    // `Cargo.lock`.
    profile.push_str("\n;; The exported tree: read, never written (C7.3/C7.4, pass 2).\n");
    profile.push_str(&format!("(deny file-write* (subpath {}))\n", quoted(&tree)));
    if matches!(role, ChecksRole::Shared) {
        profile.push_str(&format!(
            "(allow file-write* (regex #\"^{}/(.+/)?Cargo\\.lock$\"))\n",
            sbpl_regex_escape(&tree.to_string_lossy())
        ));
    }
    let project_dir = aux.join("p");
    // Each pipe in a folder of its own, which neither side may create a
    // file in; only its writer writes the pipe, only its reader reads it
    // (pass 4, D6).
    let [(up_dir, up), (down_dir, down)] = crate::council::checks::exec::PIPES;
    let (up_dir, down_dir) = (aux.join(up_dir), aux.join(down_dir));
    let (up, down) = (up_dir.join(up), down_dir.join(down));
    let profiles = [run_dir.join("jail.sb"), run_dir.join("project.sb")];
    // The two temporary folders (pass 5), siblings under `aux/t`, which
    // neither side may change: the runner's (closed to the project) and the
    // project's work folder (both read and write it: a check's `tmp_path`).
    let temporary = aux.join("t");
    let work = aux.join(crate::council::checks::exec::PROJECT_WORK);
    let siblings = format!(
        "(deny file-write* (regex #\"^{}(/[^/]*)?$\"))\n",
        sbpl_regex_escape(&temporary.to_string_lossy())
    );
    let pipes_rules = |writes: &Path, reads: &Path| {
        format!(
            "(deny file-read* file-write* (subpath {}) (subpath {}))\n(allow file-read-metadata (literal {}) (literal {}))\n(allow file-write-data (literal {}))\n(allow file-read-data (literal {}))\n",
            quoted(&up_dir),
            quoted(&down_dir),
            quoted(writes),
            quoted(reads),
            quoted(writes),
            quoted(reads)
        )
    };
    match role {
        ChecksRole::Shared => {}
        ChecksRole::Runner { checks, mirror } => {
            let mirror = std::fs::canonicalize(mirror).unwrap_or_else(|_| mirror.to_path_buf());
            profile.push_str(
                "\n;; The checks' runner reads its own folder: the checks, never the project (passes 3 and 4).\n",
            );
            // Nothing of the tree: neither its files, nor their names, nor
            // their sizes.
            profile.push_str(&format!("(deny file-read* (subpath {}))\n", quoted(&tree)));
            profile.push_str(&format!(
                "(deny file-read* (subpath {}))\n",
                quoted(&mirror)
            ));
            profile.push_str(&format!(
                "(allow file-read* (literal {}) (regex #\"^{}/(.+/)?package\\.json$\") (subpath {})",
                quoted(&mirror),
                sbpl_regex_escape(&mirror.to_string_lossy()),
                quoted(&mirror.join("node_modules"))
            ));
            for check in checks {
                let file = mirror.join(check);
                profile.push_str(&format!(" (literal {})", quoted(&file)));
                let mut parent = file.parent();
                while let Some(dir) = parent {
                    if !dir.starts_with(&mirror) || dir == mirror {
                        break;
                    }
                    profile.push_str(&format!(" (literal {})", quoted(dir)));
                    parent = dir.parent();
                }
            }
            profile.push_str(")\n");
            profile.push_str(&format!(
                "(deny file-read* file-write* (subpath {}))\n",
                quoted(&project_dir)
            ));
            profile.push_str(&pipes_rules(&up, &down));
            profile.push_str(&siblings);
            // Pass 9 (B4): nor the run's folder by its names, nor the two
            // profiles.
            profile.push_str(&format!(
                "(deny file-read-data (literal {}))\n(deny file-read* (literal {}) (literal {}))\n",
                quoted(&run_dir),
                quoted(&profiles[0]),
                quoted(&profiles[1])
            ));
        }
        ChecksRole::Project { server, mirror } => {
            let mirror = std::fs::canonicalize(mirror).unwrap_or_else(|_| mirror.to_path_buf());
            profile.push_str(
                "\n;; The project's own process (passes 3 and 4): its folder, its pipe, nothing else.\n",
            );
            profile.push_str(&format!(
                "(deny file-write* (require-not (subpath {})))\n",
                quoted(&project_dir)
            ));
            profile.push_str(
                "(allow file-write* (literal \"/dev/null\") (literal \"/dev/dtracehelper\"))\n",
            );
            profile.push_str(&format!(
                "(deny file-read* (subpath {}) (subpath {}) (literal {}) (literal {}))\n",
                quoted(&aux),
                quoted(&mirror),
                quoted(&profiles[0]),
                quoted(&profiles[1])
            ));
            profile.push_str(&format!(
                "(allow file-read-metadata (literal {}) (literal {}))\n(allow file-read* (subpath {}) (subpath {}) (literal {}))\n(allow file-write* (subpath {}))\n",
                quoted(&aux),
                quoted(&temporary),
                quoted(&project_dir),
                quoted(&work),
                sbpl_quote(&server.to_string_lossy()),
                quoted(&work)
            ));
            profile.push_str(&pipes_rules(&down, &up));
            profile.push_str(&siblings);
            // Pass 9 (B4): nor the run's folder by its names.
            profile.push_str(&format!(
                "(deny file-read-data (literal {}))\n",
                quoted(&run_dir)
            ));
            profile.push_str("(deny signal)\n(allow signal (target self))\n");
        }
    }
    // The run's network (lot C4.1), with no port at all: a check, and the
    // builder's code it runs, reach nothing outside the machine and nothing
    // on it either (pass 2 of C7.3/C7.4). Last: the last matching rule wins.
    profile.push_str(&crate::code::egress_proxy::profile::network_section(&[]));
    Some(profile)
}

/// Off macOS there is no jail: no profile, and nothing runs.
#[cfg(not(target_os = "macos"))]
pub(crate) fn checks_jail_profile_for(
    _data_dir: &Path,
    _run_dir: &Path,
    _jail_tmp: &Path,
    _role: ChecksRole<'_>,
) -> Option<String> {
    None
}

/// Off macOS there is no jail: no profile, and nothing runs.
#[cfg(all(test, not(target_os = "macos")))]
pub(crate) fn checks_jail_profile(
    _data_dir: &Path,
    _run_dir: &Path,
    _jail_tmp: &Path,
) -> Option<String> {
    None
}
