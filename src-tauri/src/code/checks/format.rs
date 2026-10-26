//! The formatter a file of a working folder is formatted with, and how.
//!
//! A formatter is chosen only when the project configures it, from the
//! file's folder up to the working folder's root: biome where a
//! `biome.json` is, prettier where a prettier config or dependency is,
//! rustfmt in a Cargo package, ruff where ruff formats (not where black
//! does), gofmt in a Go module, shfmt when the project names it. Every plan
//! reads the file on standard input and writes the formatted text on
//! standard output, so the runtime's plugin can format the text as it was
//! before the edit too, and write nothing itself until it decided.
//!
//! A plan says whose code it runs. A formatter from the toolchain (rustfmt,
//! gofmt, and biome, prettier, ruff or shfmt found on the runtime's `PATH`)
//! with a configuration that is data runs freely. One whose program is in
//! the folder (`node_modules/.bin`, `.venv/bin`) or whose configuration is
//! code (`prettier.config.js`, a `.prettierrc` naming plugins, a shared
//! config package, biome plugins) is the repository's own code: it carries
//! a fingerprint and the id of the `run_checks` entry the person confirms
//! it through, and runs only once they did (ADR-0125 addendum).

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::detect::fingerprint;
use super::read_small;

/// The formatters Sub Rosa knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Formatter {
    Biome,
    Prettier,
    Rustfmt,
    Ruff,
    Gofmt,
    Shfmt,
}

impl Formatter {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Biome => "biome",
            Self::Prettier => "prettier",
            Self::Rustfmt => "rustfmt",
            Self::Ruff => "ruff",
            Self::Gofmt => "gofmt",
            Self::Shfmt => "shfmt",
        }
    }
}

/// Whose code a formatter runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    /// The toolchain's program with a configuration that is data.
    Toolchain,
    /// A program in the folder, or a configuration that is code.
    Project,
}

/// How to format one file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FormatterPlan {
    pub path: String,
    pub formatter: &'static str,
    /// The program first: an absolute path to the project's own copy when
    /// it has one, else a name the runtime looks up on its `PATH`. The file
    /// goes in on standard input, its formatted text comes out on standard
    /// output.
    pub argv: Vec<String>,
    pub cwd: String,
    pub trust: Trust,
    /// For a project formatter: what the person confirms (the program, its
    /// configuration, the lockfile), and the `run_checks` entry they
    /// confirm it through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check_id: Option<String>,
    /// The files that make it project code, for the person.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub because: Vec<String>,
}

const BIOME_CONFIGS: &[&str] = &["biome.json", "biome.jsonc"];
const BIOME_EXTENSIONS: &[&str] = &[
    "js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts", "json", "jsonc", "css", "graphql", "gql",
];
/// Prettier configurations that may be data: plain JSON without plugins
/// (`.prettierrc` itself is JSON or YAML; YAML, TOML and JSON5 are counted as
/// the project's code, a format the app does not verify).
const PRETTIER_DATA_CONFIGS: &[&str] = &[
    ".prettierrc",
    ".prettierrc.json",
    ".prettierrc.json5",
    ".prettierrc.yaml",
    ".prettierrc.yml",
    ".prettierrc.toml",
];
/// Prettier configurations that are code.
const PRETTIER_CODE_CONFIGS: &[&str] = &[
    ".prettierrc.js",
    ".prettierrc.cjs",
    ".prettierrc.mjs",
    ".prettierrc.ts",
    ".prettierrc.cts",
    ".prettierrc.mts",
    "prettier.config.js",
    "prettier.config.cjs",
    "prettier.config.mjs",
    "prettier.config.ts",
    "prettier.config.cts",
    "prettier.config.mts",
];
const PRETTIER_EXTENSIONS: &[&str] = &[
    "js",
    "jsx",
    "ts",
    "tsx",
    "mjs",
    "cjs",
    "mts",
    "cts",
    "json",
    "json5",
    "css",
    "scss",
    "less",
    "md",
    "mdx",
    "yaml",
    "yml",
    "html",
    "vue",
    "graphql",
    "gql",
    "hbs",
    "handlebars",
];
const RUFF_CONFIGS: &[&str] = &["ruff.toml", ".ruff.toml"];
/// Where a project that uses shfmt says so.
const SHFMT_MENTIONS: &[&str] = &[
    "Makefile",
    "package.json",
    ".pre-commit-config.yaml",
    ".editorconfig",
    "lefthook.yml",
    "justfile",
];
/// The lockfiles whose change re-asks for a project formatter.
const LOCKFILES: &[&str] = &[
    "pnpm-lock.yaml",
    "package-lock.json",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
    "uv.lock",
    "poetry.lock",
];
/// Folders no edit's formatting reaches: dependencies and build output.
const SKIPPED_DIRS: &[&str] = &["node_modules", ".git", "target", "vendor", ".venv"];

/// A representative file name per formatter, for the formatters a folder
/// configures at a level ([`project_entries`]).
const SAMPLES: &[&str] = &[
    "__subrosa__.ts",
    "__subrosa__.md",
    "__subrosa__.py",
    "__subrosa__.rs",
];

/// The plan for `file` (inside `root`, both resolved), if the project
/// formats files like it.
#[must_use]
pub fn formatter_for(root: &Path, file: &Path) -> Option<FormatterPlan> {
    let relative = file.strip_prefix(root).ok()?;
    if relative.components().any(|part| {
        SKIPPED_DIRS
            .iter()
            .any(|skipped| part.as_os_str() == *skipped)
    }) {
        return None;
    }
    let extension = file
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())?;
    let ext = extension.as_str();
    let dirs = folders(root, file);
    let path = file.to_string_lossy().into_owned();
    let package_dir = nearest(&dirs, |dir| dir.join("package.json").is_file());

    if BIOME_EXTENSIONS.contains(&ext) {
        if let Some(config_dir) = nearest(&dirs, |dir| has_any(dir, BIOME_CONFIGS)) {
            let program = node_bin(&dirs, "biome");
            let config = first_of(config_dir, BIOME_CONFIGS);
            let code_config = config
                .as_ref()
                .and_then(|path| read_small(path))
                .is_some_and(|text| text.contains("\"plugins\""));
            return Some(project_or_toolchain(
                root,
                Formatter::Biome,
                vec![
                    program.clone(),
                    "format".into(),
                    format!("--stdin-file-path={path}"),
                ],
                package_dir.unwrap_or(config_dir),
                path,
                &program,
                config.into_iter().collect(),
                code_config,
            ));
        }
    }
    if PRETTIER_EXTENSIONS.contains(&ext) {
        if let Some((config_dir, configs, code_config)) = prettier_config(&dirs) {
            let program = node_bin(&dirs, "prettier");
            let mut argv = vec![program.clone()];
            argv.extend(prettier_ignores(&dirs));
            argv.extend(["--stdin-filepath".to_string(), path.clone()]);
            return Some(project_or_toolchain(
                root,
                Formatter::Prettier,
                argv,
                package_dir.unwrap_or(config_dir),
                path,
                &program,
                configs,
                code_config,
            ));
        }
    }
    let parent = file.parent().unwrap_or(root);
    match ext {
        "rs" => {
            nearest(&dirs, |dir| dir.join("Cargo.toml").is_file())?;
            let edition = edition(&dirs);
            let argv = vec!["rustfmt".into(), "--edition".into(), edition];
            // A toolchain pinned by `path` runs the folder's own binaries:
            // rustfmt is the project's code then, confirmed like any other.
            if let Some(file) = custom_rust_toolchain(&dirs) {
                return Some(project_or_toolchain(
                    root,
                    Formatter::Rustfmt,
                    argv,
                    parent,
                    path,
                    "rustfmt",
                    vec![file],
                    true,
                ));
            }
            // rustfmt looks for its config from the folder it runs in.
            Some(toolchain(Formatter::Rustfmt, argv, parent, path))
        }
        "py" | "pyi" => {
            let config_dir = nearest(&dirs, formats_with_ruff)?;
            let program = dirs
                .iter()
                .map(|dir| dir.join(".venv").join("bin").join("ruff"))
                .find(|candidate| candidate.is_file())
                .map_or_else(
                    || "ruff".into(),
                    |found| found.to_string_lossy().into_owned(),
                );
            let configs = [
                config_dir.join("ruff.toml"),
                config_dir.join(".ruff.toml"),
                config_dir.join("pyproject.toml"),
            ]
            .into_iter()
            .filter(|path| path.is_file())
            .collect();
            Some(project_or_toolchain(
                root,
                Formatter::Ruff,
                vec![
                    program.clone(),
                    "format".into(),
                    "--force-exclude".into(),
                    "--stdin-filename".into(),
                    path.clone(),
                    "-".into(),
                ],
                config_dir,
                path,
                &program,
                configs,
                false,
            ))
        }
        "go" => {
            let module_dir = nearest(&dirs, |dir| dir.join("go.mod").is_file())?;
            Some(toolchain(
                Formatter::Gofmt,
                vec!["gofmt".into()],
                module_dir,
                path,
            ))
        }
        "sh" | "bash" if mentions_shfmt(root) => Some(toolchain(
            Formatter::Shfmt,
            vec!["shfmt".into(), "--filename".into(), path.clone()],
            root,
            path,
        )),
        _ => None,
    }
}

fn toolchain(formatter: Formatter, argv: Vec<String>, cwd: &Path, path: String) -> FormatterPlan {
    FormatterPlan {
        path,
        formatter: formatter.name(),
        argv,
        cwd: cwd.to_string_lossy().into_owned(),
        trust: Trust::Toolchain,
        fingerprint: None,
        check_id: None,
        because: Vec::new(),
    }
}

/// A plan whose program is in the folder, or whose configuration is code,
/// is the project's: fingerprinted over the program, its configuration and
/// the lockfile, and confirmed through its `run_checks` entry.
#[allow(clippy::too_many_arguments)]
fn project_or_toolchain(
    root: &Path,
    formatter: Formatter,
    argv: Vec<String>,
    cwd: &Path,
    path: String,
    program: &str,
    configs: Vec<PathBuf>,
    code_config: bool,
) -> FormatterPlan {
    let program_inside = Path::new(program).is_absolute() && Path::new(program).starts_with(root);
    let mut plan = toolchain(formatter, argv, cwd, path);
    if !program_inside && !code_config {
        return plan;
    }
    let mut because = Vec::new();
    if program_inside {
        because.push(relative(root, Path::new(program)));
    }
    let mut definition = String::new();
    for config in &configs {
        because.push(relative(root, config));
        definition.push_str(&relative(root, config));
        definition.push('\n');
        definition.push_str(&read_small(config).unwrap_or_default());
        definition.push('\n');
    }
    for lockfile in LOCKFILES {
        let lock = cwd.join(lockfile);
        if let Some(text) = read_small(&lock).or_else(|| read_small(&root.join(lockfile))) {
            definition.push_str(lockfile);
            definition.push('\n');
            definition.push_str(&text);
        }
    }
    let dir = relative(root, cwd);
    plan.trust = Trust::Project;
    plan.fingerprint = Some(fingerprint(
        &root.to_string_lossy(),
        &[formatter.name().to_string(), program.to_string()],
        &definition,
    ));
    plan.check_id = Some(if dir.is_empty() {
        format!("format:{}", formatter.name())
    } else {
        format!("format:{}:{dir}", formatter.name())
    });
    plan.because = because;
    plan
}

/// The formatters the root itself configures, for the detection listing.
pub(super) fn configured(root: &Path) -> Vec<&'static str> {
    let mut found = Vec::new();
    if has_any(root, BIOME_CONFIGS) {
        found.push(Formatter::Biome.name());
    }
    if prettier_config(&[root.to_path_buf()]).is_some() {
        found.push(Formatter::Prettier.name());
    }
    if root.join("Cargo.toml").is_file() {
        found.push(Formatter::Rustfmt.name());
    }
    if formats_with_ruff(root) {
        found.push(Formatter::Ruff.name());
    }
    if root.join("go.mod").is_file() {
        found.push(Formatter::Gofmt.name());
    }
    if mentions_shfmt(root) {
        found.push(Formatter::Shfmt.name());
    }
    found
}

/// The project formatters `run_checks` offers to confirm: the root's, and
/// those of `files` (recently edited files whose formatter waits for the
/// person), once per entry id.
pub(super) fn project_entries(root: &Path, files: &[PathBuf]) -> Vec<FormatterPlan> {
    let mut plans: Vec<FormatterPlan> = Vec::new();
    let samples = SAMPLES.iter().map(|name| root.join(name));
    for file in samples.chain(files.iter().cloned()) {
        let Some(plan) = formatter_for(root, &file) else {
            continue;
        };
        if plan.trust == Trust::Project
            && !plans.iter().any(|known| known.check_id == plan.check_id)
        {
            plans.push(plan);
        }
    }
    plans
}

/// The sample files that make the `format:<name>[:<folder>]` entry appear
/// in a detection: the formatters of that folder.
pub(super) fn samples_for_entry(root: &Path, id: &str) -> Vec<PathBuf> {
    let Some(rest) = id.strip_prefix("format:") else {
        return Vec::new();
    };
    let dir = match rest.split_once(':') {
        Some((_, folder)) if !folder.is_empty() => {
            let relative = Path::new(folder);
            if relative.is_absolute()
                || relative
                    .components()
                    .any(|part| matches!(part, std::path::Component::ParentDir))
            {
                return Vec::new();
            }
            root.join(relative)
        }
        _ => root.to_path_buf(),
    };
    SAMPLES.iter().map(|name| dir.join(name)).collect()
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|rel| rel.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
}

/// The file's folder, then each parent up to and including the root.
fn folders(root: &Path, file: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut current = file.parent();
    while let Some(dir) = current {
        if !dir.starts_with(root) {
            break;
        }
        dirs.push(dir.to_path_buf());
        if dir == root {
            break;
        }
        current = dir.parent();
    }
    dirs
}

fn nearest(dirs: &[PathBuf], test: impl Fn(&Path) -> bool) -> Option<&Path> {
    dirs.iter().map(PathBuf::as_path).find(|dir| test(dir))
}

fn has_any(dir: &Path, names: &[&str]) -> bool {
    names.iter().any(|name| dir.join(name).is_file())
}

fn first_of(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    names
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

/// The project's own copy of a Node formatter (the nearest
/// `node_modules/.bin` from the file up to the root: a workspace package's,
/// or the workspace root's), else its name.
fn node_bin(dirs: &[PathBuf], name: &str) -> String {
    dirs.iter()
        .map(|dir| dir.join("node_modules").join(".bin").join(name))
        .find(|candidate| candidate.exists())
        .map_or_else(
            || name.to_string(),
            |found| found.to_string_lossy().into_owned(),
        )
}

/// The nearest prettier configuration: its folder, its files, and whether
/// it is code (a script, plugins, a shared config package).
fn prettier_config(dirs: &[PathBuf]) -> Option<(&Path, Vec<PathBuf>, bool)> {
    for dir in dirs {
        if let Some(code) = first_of(dir, PRETTIER_CODE_CONFIGS) {
            return Some((dir.as_path(), vec![code], true));
        }
        if let Some(data) = first_of(dir, PRETTIER_DATA_CONFIGS) {
            return Some((
                dir.as_path(),
                vec![data.clone()],
                !plain_json_without_plugins(&data),
            ));
        }
        let package = dir.join("package.json");
        let Some(value) = read_small(&package)
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        else {
            continue;
        };
        if let Some(config) = value.get("prettier") {
            // A string names a shared config package or a file: code.
            let code = !config.is_object() || !prettier_data(config);
            return Some((dir.as_path(), vec![package], code));
        }
        let depends = ["dependencies", "devDependencies"].iter().any(|key| {
            value
                .get(*key)
                .and_then(serde_json::Value::as_object)
                .is_some_and(|deps| deps.contains_key("prettier"))
        });
        if depends {
            return Some((dir.as_path(), vec![package], false));
        }
    }
    None
}

/// A prettier configuration that is plain JSON (an object) with no
/// `plugins` key at any depth (`overrides[].options` included) and no
/// `parser` that names a file: data. Anything else is treated as code.
fn plain_json_without_plugins(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name != ".prettierrc" && name != ".prettierrc.json" {
        return false;
    }
    read_small(path)
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .is_some_and(|value| value.is_object() && prettier_data(&value))
}

/// No `plugins` anywhere and no `parser` that looks like a path, in a
/// prettier configuration (or the object under package.json `prettier`).
fn prettier_data(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(map) => map.iter().all(|(key, inner)| {
            if key == "plugins" {
                return false;
            }
            if key == "parser" {
                if let Some(parser) = inner.as_str() {
                    let path_like = parser.contains('/')
                        || parser.contains('\\')
                        || parser.starts_with('.')
                        || [".js", ".cjs", ".mjs", ".ts", ".cts", ".mts"]
                            .iter()
                            .any(|ext| parser.ends_with(ext));
                    if path_like {
                        return false;
                    }
                }
            }
            prettier_data(inner)
        }),
        serde_json::Value::Array(items) => items.iter().all(prettier_data),
        _ => true,
    }
}

/// The `rust-toolchain(.toml)` rustup would read for the file (the nearest
/// folder that has one), when it may run the folder's own binaries. Fails
/// closed: a toolchain file that cannot be read (a link, which rustup
/// follows; a file too large; not a plain file) or proven to name no `path`
/// (TOML that does not parse, other than the legacy one-line channel) counts
/// as pinning one. A `path` under `toolchain` in any TOML form (a table, an
/// inline table, a dotted key) does.
fn custom_rust_toolchain(dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in dirs {
        let present: Vec<PathBuf> = ["rust-toolchain.toml", "rust-toolchain"]
            .iter()
            .map(|name| dir.join(name))
            .filter(|file| std::fs::symlink_metadata(file).is_ok())
            .collect();
        if present.is_empty() {
            continue;
        }
        for file in present {
            let Some(text) = read_small(&file) else {
                return Some(file);
            };
            let pinned = match text.parse::<toml::Table>() {
                Ok(table) => match table.get("toolchain") {
                    Some(toml::Value::Table(toolchain)) => toolchain.contains_key("path"),
                    Some(_) => true,
                    None => false,
                },
                Err(_) => !legacy_channel(&file, &text),
            };
            if pinned {
                return Some(file);
            }
        }
        // The nearest toolchain file decides, as for rustup.
        return None;
    }
    None
}

/// The legacy `rust-toolchain` form: one channel name on one line.
fn legacy_channel(file: &Path, text: &str) -> bool {
    let name_ok = file
        .file_name()
        .is_some_and(|name| name == "rust-toolchain");
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    name_ok
        && lines.len() == 1
        && lines[0]
            .trim()
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The nearest `.prettierignore` and `.gitignore` from the file up to the
/// root, as prettier `--ignore-path` arguments: a workspace root's ignore
/// file applies to its packages too.
fn prettier_ignores(dirs: &[PathBuf]) -> Vec<String> {
    let mut args = Vec::new();
    for name in [".gitignore", ".prettierignore"] {
        if let Some(found) = dirs
            .iter()
            .map(|dir| dir.join(name))
            .find(|path| path.is_file())
        {
            args.push("--ignore-path".to_string());
            args.push(found.to_string_lossy().into_owned());
        }
    }
    args
}

/// Ruff formats here: ruff is configured, and black is not (a project that
/// formats with black and lints with ruff keeps black's style).
fn formats_with_ruff(dir: &Path) -> bool {
    let pyproject = read_small(&dir.join("pyproject.toml"));
    if pyproject
        .as_deref()
        .is_some_and(|text| text.contains("[tool.black"))
    {
        return false;
    }
    has_any(dir, RUFF_CONFIGS) || pyproject.is_some_and(|text| text.contains("[tool.ruff"))
}

fn mentions_shfmt(root: &Path) -> bool {
    SHFMT_MENTIONS
        .iter()
        .any(|name| read_small(&root.join(name)).is_some_and(|text| text.contains("shfmt")))
}

/// The edition of the nearest Cargo manifest that states one (a member that
/// inherits it from its workspace finds it in the workspace's manifest),
/// else Cargo's default.
fn edition(dirs: &[PathBuf]) -> String {
    for dir in dirs {
        let Some(text) = read_small(&dir.join("Cargo.toml")) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            let Some(rest) = line.strip_prefix("edition") else {
                continue;
            };
            let Some(value) = rest.trim_start().strip_prefix('=') else {
                continue;
            };
            let value = value.trim().trim_matches('"').trim_matches('\'');
            if value.len() == 4 && value.chars().all(|ch| ch.is_ascii_digit()) {
                return value.to_string();
            }
        }
    }
    "2015".to_string()
}
