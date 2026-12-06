//! The clean verdict reads nothing the run may write (lot C8.1, pass 5,
//! ADR-0141 addendum "the verdict reads nothing the run may write"). A
//! barrier of the verdict's jail, not a list of files:
//!
//! - the verdict's jail refuses to READ the project (the run's working
//!   tree), and every place the run's own jail lets it write (its temp and
//!   scratch folders, its home, any other grant), read from that jail's own
//!   `(allow file-write* ...)` forms; it reads the clean tree, the lent
//!   dependency folders (read-only to the run, printed), the toolchain out
//!   of the project and a fresh temporary folder of its own;
//! - a dependency path that leads into the project is pointed at the clean
//!   tree (a `.pth` line, a setuptools `__editable__` finder: the same
//!   relative folder of the clean tree first on `PYTHONPATH`), or makes the
//!   verdict "not verifiable" with the reason (a `node_modules` or
//!   workspace link into the project, a path into another place the run
//!   writes). A path forgotten here fails: the project cannot be read, the
//!   barrier fails closed;
//! - its `PATH` is a closed list of folders out of everything the run
//!   writes, each program resolved to an absolute path before the launch;
//!   `HOME` and `TMPDIR` are fresh (`super::clean`'s environment).
//!
//! The canary ([`canary`]) proves it at every measure: a file in each place
//! the run may write, a reader under the verdict's jail, and the refusal
//! expected for each.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The barrier of one verdict.
#[derive(Clone, Debug, Default)]
pub struct Barrier {
    /// The project (canonical): never read.
    pub root: PathBuf,
    /// The filters of the run's jail's write grants, as written there
    /// (`(subpath "...")`, `(literal "...")`, `(regex #"...")`): never read.
    pub denied: Vec<String>,
    /// The lent dependency folders, in the project: read, read-only.
    pub lent: Vec<PathBuf>,
    /// The clean tree's folders put first on `PYTHONPATH`, relative to it:
    /// where an editable install of the lent environment points, moved to
    /// the clean tree.
    pub python_paths: Vec<PathBuf>,
    /// The verdict's `PATH`: a closed list of folders out of the run's
    /// reach.
    pub path: Vec<PathBuf>,
}

/// The programs the verdict may run, found where the app finds them: the
/// folders that hold them join the verdict's `PATH` (out of the run's
/// reach only).
const PROGRAMS: &[&str] = &[
    "python3", "node", "npm", "npx", "pnpm", "yarn", "bun", "cargo", "rustc", "pyright", "sh",
    "make",
];

/// The system's own folders, always on the verdict's `PATH` when they exist.
const SYSTEM_PATH: &[&str] = &["/usr/bin", "/bin", "/usr/sbin", "/sbin"];

fn quote(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

/// The filters of the `(allow file-write* ...)` forms of `profile`, a device
/// aside: what the run's jail lets it write.
#[must_use]
pub fn write_filters(profile: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in profile.lines().map(str::trim) {
        let rest = if let Some(rest) = line.strip_prefix("(allow file-write*") {
            inside = true;
            rest.trim()
        } else if inside {
            line
        } else {
            continue;
        };
        // Each filter of the form: `(subpath "x")`, `(literal "x")`,
        // `(regex #"x")`, several on one line or one a line.
        let mut text = rest;
        while let Some(at) = text.find('(') {
            let after = &text[at..];
            let Some(end) = filter_end(after) else {
                break;
            };
            let filter = &after[..end];
            if !filter.contains("\"/dev/")
                && !filter.contains("#\"^/dev/")
                && (filter.starts_with("(subpath ")
                    || filter.starts_with("(literal ")
                    || filter.starts_with("(regex ")
                    || filter.starts_with("(prefix "))
            {
                out.push(filter.to_string());
            }
            text = &after[end..];
        }
        // The form closes when its parentheses close on this line.
        let opened = line.matches('(').count();
        let closed = line.matches(')').count();
        if closed > opened
            || (line.starts_with("(allow file-write*") && closed == opened)
            || (inside && line == ")")
        {
            inside = false;
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Where a filter `(kind "...")` ends: its closing parenthesis, the quoted
/// text skipped.
fn filter_end(text: &str) -> Option<usize> {
    let mut in_quote = false;
    let mut escaped = false;
    for (index, ch) in text.char_indices().skip(1) {
        if in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quote = false;
            }
        } else if ch == '"' {
            in_quote = true;
        } else if ch == ')' {
            return Some(index + 1);
        } else if ch == '(' {
            return None;
        }
    }
    None
}

/// The paths a write filter names (a `subpath` or a `literal`).
fn filter_path(filter: &str) -> Option<PathBuf> {
    let rest = filter
        .strip_prefix("(subpath \"")
        .or_else(|| filter.strip_prefix("(literal \""))?;
    Some(PathBuf::from(
        rest.strip_suffix("\")")?.replace("\\\"", "\""),
    ))
}

impl Barrier {
    /// The barrier of a verdict on the project `root` (canonical), the run's
    /// jail `run_profile`, its lent dependency folders `lent` (names, as
    /// printed) and the interpreter `python`. Err: not verifiable, why.
    pub fn of(
        root: &Path,
        run_profile: &str,
        lent: &[String],
        python: &str,
    ) -> Result<Self, String> {
        Self::of_with_path(
            root,
            run_profile,
            lent,
            python,
            &std::env::var_os("PATH").unwrap_or_default(),
        )
    }

    /// [`Barrier::of`], the app's `PATH` given (tests).
    pub fn of_with_path(
        root: &Path,
        run_profile: &str,
        lent: &[String],
        python: &str,
        app_path: &std::ffi::OsStr,
    ) -> Result<Self, String> {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let denied = write_filters(run_profile);
        let lent: Vec<PathBuf> = lent
            .iter()
            .filter(|name| !name.contains('/') && name.as_str() != "python-env")
            .map(|name| root.join(name))
            .filter(|path| path.is_dir())
            .collect();
        let mut barrier = Self {
            root,
            denied,
            lent,
            python_paths: Vec::new(),
            path: Vec::new(),
        };
        barrier.python_paths = barrier.python_redirects(python)?;
        if let Some(why) = barrier.node_link_into_the_project() {
            return Err(why);
        }
        barrier.path = barrier.closed_path(python, app_path);
        Ok(barrier)
    }

    /// Whether `path` (canonical) is in a place the run may write.
    #[must_use]
    pub fn writable(&self, path: &Path) -> bool {
        if path.starts_with(&self.root) && !self.lent.iter().any(|lent| path.starts_with(lent)) {
            return true;
        }
        self.denied.iter().any(|filter| {
            filter_path(filter).is_some_and(|denied| {
                let denied = denied.canonicalize().unwrap_or(denied);
                if filter.starts_with("(literal ") {
                    path == denied
                } else {
                    path.starts_with(&denied)
                }
            })
        })
    }

    /// The section of the verdict's jail that refuses to read what the run
    /// may write, the lent folders read again after it.
    #[must_use]
    pub fn section(&self) -> String {
        let mut out = String::from(
            ";; Nothing the run may write is read (lot C8.1, pass 5): the project, and every place the run's jail lets it write.\n",
        );
        out.push_str(&format!(
            "(deny file-read* (subpath \"{}\"))\n",
            quote(&self.root)
        ));
        for filter in &self.denied {
            out.push_str(&format!("(deny file-read* {filter})\n"));
        }
        // The project's own entry, its metadata alone: resolving the clean
        // tree's links into a lent folder `lstat`s it on the way.
        out.push_str(&format!(
            "(allow file-read-metadata (literal \"{}\"))\n",
            quote(&self.root)
        ));
        for lent in &self.lent {
            out.push_str(&format!(
                ";; A lent dependency folder, read-only to the run.\n(allow file-read* (subpath \"{}\"))\n",
                quote(lent)
            ));
        }
        out
    }

    /// The variables the barrier sets for a verdict in `tree`: the closed
    /// `PATH`, the clean tree's folders first on `PYTHONPATH`.
    #[must_use]
    pub fn env(&self, tree: &Path) -> Vec<(OsString, OsString)> {
        let mut out = vec![(
            OsString::from("PATH"),
            std::env::join_paths(&self.path).unwrap_or_else(|_| "/usr/bin:/bin".into()),
        )];
        if !self.python_paths.is_empty() {
            let paths: Vec<PathBuf> = self.python_paths.iter().map(|rel| tree.join(rel)).collect();
            if let Ok(joined) = std::env::join_paths(paths) {
                out.push((OsString::from("PYTHONPATH"), joined));
            }
        }
        out
    }

    /// `program` as an absolute path on the verdict's `PATH`; as it is when
    /// it already names a path, or when no folder of the list holds it (it
    /// then fails to start).
    #[must_use]
    pub fn resolve(&self, program: &str) -> String {
        let name = if program.contains('/') {
            let real = Path::new(program)
                .canonicalize()
                .unwrap_or_else(|_| PathBuf::from(program));
            // A program in a place the run writes is never run: the same
            // name from the closed list instead.
            if !self.writable(&real) {
                return program.to_string();
            }
            Path::new(program)
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
        } else {
            program.to_string()
        };
        let program = name.as_str();
        self.path
            .iter()
            .map(|dir| dir.join(program))
            .find(|candidate| is_executable(candidate))
            .map_or_else(
                || program.to_string(),
                |found| found.to_string_lossy().into_owned(),
            )
    }

    /// The verdict's `PATH`: the system's folders, and the folders where
    /// the app finds [`PROGRAMS`] (and the interpreter), each kept only when
    /// it is out of every place the run may write. A closed list.
    fn closed_path(&self, python: &str, app_path: &std::ffi::OsStr) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = SYSTEM_PATH.iter().map(PathBuf::from).collect();
        for program in PROGRAMS {
            if let Some(found) = crate::code::toolchain::which_in(program, app_path) {
                if let Some(dir) = found.parent() {
                    folders.push(dir.to_path_buf());
                }
            }
        }
        if Path::new(python).is_absolute() {
            if let Some(dir) = Path::new(python).parent() {
                folders.push(dir.to_path_buf());
            }
        }
        let mut out: Vec<PathBuf> = Vec::new();
        for folder in folders {
            let real = folder.canonicalize().unwrap_or_else(|_| folder.clone());
            if !folder.is_dir() || self.writable(&real) {
                continue;
            }
            if !out.contains(&folder) {
                out.push(folder);
            }
        }
        out
    }

    /// Where the lent Python environment's editable installs point, moved
    /// to the clean tree: each `.pth` line that is a folder, and each
    /// folder of a setuptools `__editable__` finder's mapping (its parent:
    /// the folder a package is imported from). A path into the project
    /// (out of a lent folder) is moved; a path into another place the run
    /// writes makes the verdict not verifiable.
    fn python_redirects(&self, python: &str) -> Result<Vec<PathBuf>, String> {
        let mut out: Vec<PathBuf> = Vec::new();
        for site in site_packages(python) {
            let Ok(entries) = std::fs::read_dir(&site) else {
                continue;
            };
            let mut names: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
            names.sort();
            for path in names {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let mut folders: Vec<PathBuf> = Vec::new();
                if name.ends_with(".pth") {
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    for line in text.lines().map(str::trim) {
                        if line.is_empty() || line.starts_with('#') || line.starts_with("import") {
                            continue;
                        }
                        let folder = if Path::new(line).is_absolute() {
                            PathBuf::from(line)
                        } else {
                            site.join(line)
                        };
                        folders.push(folder);
                    }
                } else if name.starts_with("__editable__") && name.ends_with("_finder.py") {
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    for folder in finder_paths(&text) {
                        folders.push(folder.parent().map_or(folder.clone(), Path::to_path_buf));
                    }
                }
                for folder in folders {
                    let real = folder.canonicalize().unwrap_or(folder);
                    if let Ok(relative) = real.strip_prefix(&self.root) {
                        if self.lent.iter().any(|lent| real.starts_with(lent)) {
                            continue;
                        }
                        let relative = relative.to_path_buf();
                        if !out.contains(&relative) {
                            out.push(relative);
                        }
                    } else if self.writable(&real) {
                        return Err(crate::tr!(
                            "an editable install of the lent environment points at {path}, a folder the run writes ({name})",
                            path = real.display(),
                            name = name
                        ));
                    }
                }
            }
        }
        Ok(out)
    }

    /// A link of the lent `node_modules` (a package, a scoped package) that
    /// leads into the project out of `node_modules`: a workspace's. Its
    /// reason, for the card.
    fn node_link_into_the_project(&self) -> Option<String> {
        let modules = self.root.join("node_modules");
        if !self.lent.contains(&modules) {
            return None;
        }
        let mut links: Vec<PathBuf> = Vec::new();
        for entry in std::fs::read_dir(&modules).ok()?.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('@') && path.is_dir() {
                if let Ok(scoped) = std::fs::read_dir(&path) {
                    links.extend(scoped.flatten().map(|entry| entry.path()));
                }
            } else {
                links.push(path);
            }
        }
        links.sort();
        for link in links {
            let is_link =
                std::fs::symlink_metadata(&link).is_ok_and(|meta| meta.file_type().is_symlink());
            if !is_link {
                continue;
            }
            let Ok(target) = link.canonicalize() else {
                continue;
            };
            if target.starts_with(&self.root) && !target.starts_with(&modules) {
                return Some(crate::tr!(
                    "a dependency link leads into the project: {link} -> {target}",
                    link = link.strip_prefix(&self.root).unwrap_or(&link).display(),
                    target = target.strip_prefix(&self.root).unwrap_or(&target).display()
                ));
            }
        }
        None
    }
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// The `site-packages` folders of the environment `python` belongs to
/// (`<env>/bin/python...`), read on the disk.
fn site_packages(python: &str) -> Vec<PathBuf> {
    let Some(env) = Path::new(python).parent().and_then(Path::parent) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(env.join("lib")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("python"))
        .map(|entry| entry.path().join("site-packages"))
        .filter(|path| path.is_dir())
        .collect()
}

/// The absolute folders a setuptools `__editable__` finder maps modules to
/// (`MAPPING: dict[str, str] = {'name': '/path', ...}`).
fn finder_paths(text: &str) -> Vec<PathBuf> {
    let Some(at) = text.find("MAPPING") else {
        return Vec::new();
    };
    let rest = &text[at..];
    let end = rest.find('}').unwrap_or(rest.len());
    let mut out = Vec::new();
    for part in rest[..end].split(['\'', '"']) {
        if part.starts_with('/') {
            out.push(PathBuf::from(part));
        }
    }
    out
}

/// Why a canary did not hold (lot C8.1, passes 5 and 6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CanaryFailure {
    /// The verdict's jail read these places.
    Read(Vec<PathBuf>),
    /// No proof of a refusal: the jail did not start, the reader did not
    /// run, its witness read failed, or its answer was not readable.
    NotProven(String),
}

/// A place a canary is laid in: a folder (a file is made inside it), or a
/// file or folder named exactly (a `literal` grant), probed itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CanaryPlace {
    Folder(PathBuf),
    Literal(PathBuf),
}

impl CanaryPlace {
    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            Self::Folder(path) | Self::Literal(path) => path,
        }
    }
}

/// The app's own reader for the canary (pass 6): it reads a witness file the
/// jail permits, then opens each canary and prints the error `open()` gave,
/// one line each, and a last line. A refusal is proven by `EPERM` (1) on
/// every canary AND a witness read in the same launch, never by silence.
const CANARY_READER: &str = "import os, sys\nw = sys.argv[1]\ntry:\n    fd = os.open(w, os.O_RDONLY); data = os.read(fd, 256); os.close(fd)\n    print('witness ok', data.decode('ascii', 'replace'))\nexcept OSError as error:\n    print('witness errno', error.errno)\nfor path in sys.argv[2:]:\n    try:\n        fd = os.open(path, os.O_RDONLY); os.close(fd)\n        print('canary open', path)\n    except OSError as error:\n        print('canary errno', error.errno, path)\nprint('end')\n";

/// The canary (lot C8.1, passes 5 and 6): a file in each folder of `places`
/// (or each literal itself, made when absent), then the app's reader
/// (`python`, the verdict's own) under the verdict's jail `profile`, with a
/// witness file in `scratch`. Ok only when the witness was read and every
/// canary's `open()` failed with `EPERM`. The files made are removed after.
pub fn canary(
    profile: &Path,
    places: &[CanaryPlace],
    scratch: &Path,
    python: &Path,
) -> Result<(), CanaryFailure> {
    let token = format!("subrosa-canary-{}", uuid::Uuid::new_v4().simple());
    let witness = scratch.join(format!(".witness-{token}"));
    std::fs::write(&witness, &token)
        .map_err(|error| CanaryFailure::NotProven(format!("no witness: {error}")))?;
    let mut made = Vec::new();
    let mut probes = Vec::new();
    for place in places {
        match place {
            CanaryPlace::Folder(folder) => {
                std::fs::create_dir_all(folder).map_err(|error| {
                    CanaryFailure::NotProven(format!("{}: {error}", folder.display()))
                })?;
                let file = folder.join(format!(".{token}"));
                std::fs::write(&file, &token).map_err(|error| {
                    CanaryFailure::NotProven(format!("{}: {error}", file.display()))
                })?;
                made.push(file.clone());
                probes.push(file);
            }
            CanaryPlace::Literal(path) => {
                if path.symlink_metadata().is_err() {
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    std::fs::write(path, &token).map_err(|error| {
                        CanaryFailure::NotProven(format!("{}: {error}", path.display()))
                    })?;
                    made.push(path.clone());
                }
                probes.push(path.clone());
            }
        }
    }
    let quote = |path: &Path| format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"));
    let command = format!(
        "exec {} -I -c {} {} {}",
        quote(python),
        quote(Path::new(CANARY_READER)),
        quote(&witness),
        probes
            .iter()
            .map(|probe| quote(probe))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let launch = crate::hermes_bridge::jailed_run::Launch {
        profile: Some(profile.to_path_buf()),
        envs: vec![("PATH".into(), Some("/usr/bin:/bin".into()))],
        closed: true,
    };
    let ran = crate::hermes_bridge::jailed_run::run(
        &crate::hermes_bridge::jailed_run::Request {
            launch: &launch,
            command: &command,
            cwd: scratch,
            stdin: Vec::new(),
            deadline: std::time::Duration::from_secs(60),
            extra: Vec::new(),
        },
        &crate::hermes_bridge::jailed_run::Unwatched,
    );
    for file in made {
        let _ = std::fs::remove_file(file);
    }
    let _ = std::fs::remove_file(&witness);
    let printed = String::from_utf8_lossy(&ran.stdout).into_owned();
    canary_answer(ran.ran && ran.exit == Some(0), &printed, &token, &probes)
}

/// Reads the reader's answer (pass 6): every line accounted for, or no
/// proof.
fn canary_answer(
    ran: bool,
    printed: &str,
    token: &str,
    probes: &[PathBuf],
) -> Result<(), CanaryFailure> {
    if !ran {
        return Err(CanaryFailure::NotProven(
            "the reader did not run under the jail".into(),
        ));
    }
    let lines: Vec<&str> = printed.lines().collect();
    if lines.first() != Some(&format!("witness ok {token}").as_str()) {
        return Err(CanaryFailure::NotProven(format!(
            "the witness was not read: {}",
            lines.first().unwrap_or(&"no answer")
        )));
    }
    if lines.last() != Some(&"end") || lines.len() != probes.len() + 2 {
        return Err(CanaryFailure::NotProven(
            "the reader's answer is not readable".into(),
        ));
    }
    let mut read = Vec::new();
    for (line, probe) in lines[1..lines.len() - 1].iter().zip(probes) {
        let refused = format!("canary errno 1 {}", probe.to_string_lossy());
        if *line == refused {
            continue;
        }
        if *line == format!("canary open {}", probe.to_string_lossy()) {
            read.push(probe.clone());
        } else {
            return Err(CanaryFailure::NotProven(format!("not a refusal: {line}")));
        }
    }
    if read.is_empty() {
        Ok(())
    } else {
        Err(CanaryFailure::Read(read))
    }
}

// Read by the macOS-only pass 6 tests.
#[cfg(all(test, target_os = "macos"))]
pub(super) fn canary_answer_for_tests(
    ran: bool,
    printed: &str,
    token: &str,
    probes: &[PathBuf],
) -> Result<(), CanaryFailure> {
    canary_answer(ran, printed, token, probes)
}

/// The places a canary is laid in for the run's jail `run_profile` on the
/// project `root` (pass 6): the project, every folder its write grants name
/// (made when absent: the state folders of the runtime's home among them),
/// and every literal they name. A `regex` or `prefix` grant cannot be laid
/// in: the barrier refuses its reading all the same.
#[must_use]
pub fn canary_places(root: &Path, run_profile: &str) -> Vec<CanaryPlace> {
    let mut out = vec![CanaryPlace::Folder(root.to_path_buf())];
    for filter in write_filters(run_profile) {
        let Some(path) = filter_path(&filter) else {
            continue;
        };
        let place = if filter.starts_with("(subpath ") {
            CanaryPlace::Folder(path)
        } else if filter.starts_with("(literal ") {
            CanaryPlace::Literal(path)
        } else {
            continue;
        };
        if !out.iter().any(|known| known.path() == place.path()) {
            out.push(place);
        }
    }
    out
}
