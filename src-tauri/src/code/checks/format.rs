//! The formatter a file of a working folder is formatted with, and how.
//!
//! A formatter is chosen only when the project configures it, from the
//! file's folder up to the working folder's root: biome where a
//! `biome.json` is, prettier where a prettier config or dependency is,
//! rustfmt in a Cargo package, ruff where ruff is configured, gofmt in a Go
//! module, shfmt when the project names it. Pure: the plan says what to run,
//! the runtime's plugin runs it inside the jail.

use std::path::{Path, PathBuf};

use serde::Serialize;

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

/// How to format one file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FormatterPlan {
    pub path: String,
    pub formatter: &'static str,
    /// The program first: an absolute path to the project's own copy when
    /// it has one, else a name the runtime looks up on its `PATH`.
    pub argv: Vec<String>,
    pub cwd: String,
    /// The file goes in on standard input and its formatted text comes out
    /// on standard output (rustfmt, which would otherwise also rewrite every
    /// module the file declares).
    pub stdin: bool,
}

const BIOME_CONFIGS: &[&str] = &["biome.json", "biome.jsonc"];
const BIOME_EXTENSIONS: &[&str] = &[
    "js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts", "json", "jsonc", "css", "graphql", "gql",
];
const PRETTIER_CONFIGS: &[&str] = &[
    ".prettierrc",
    ".prettierrc.json",
    ".prettierrc.json5",
    ".prettierrc.yaml",
    ".prettierrc.yml",
    ".prettierrc.toml",
    ".prettierrc.js",
    ".prettierrc.cjs",
    ".prettierrc.mjs",
    ".prettierrc.ts",
    "prettier.config.js",
    "prettier.config.cjs",
    "prettier.config.mjs",
    "prettier.config.ts",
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
/// Folders no edit's formatting reaches: dependencies and build output.
const SKIPPED_DIRS: &[&str] = &["node_modules", ".git", "target", "vendor", ".venv"];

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
    let plan = |formatter: Formatter, argv: Vec<String>, cwd: &Path, stdin: bool| FormatterPlan {
        path: path.clone(),
        formatter: formatter.name(),
        argv,
        cwd: cwd.to_string_lossy().into_owned(),
        stdin,
    };

    if BIOME_EXTENSIONS.contains(&ext) {
        if let Some(config_dir) = nearest(&dirs, |dir| has_any(dir, BIOME_CONFIGS)) {
            let program = node_bin(&dirs, "biome");
            return Some(plan(
                Formatter::Biome,
                vec![
                    program,
                    "format".into(),
                    "--write".into(),
                    "--no-errors-on-unmatched".into(),
                    path.clone(),
                ],
                config_dir,
                false,
            ));
        }
    }
    if PRETTIER_EXTENSIONS.contains(&ext) {
        if let Some(config_dir) = nearest(&dirs, uses_prettier) {
            let program = node_bin(&dirs, "prettier");
            return Some(plan(
                Formatter::Prettier,
                vec![
                    program,
                    "--write".into(),
                    "--ignore-unknown".into(),
                    path.clone(),
                ],
                config_dir,
                false,
            ));
        }
    }
    let parent = file.parent().unwrap_or(root);
    match ext {
        "rs" => {
            nearest(&dirs, |dir| dir.join("Cargo.toml").is_file())?;
            let edition = edition(&dirs);
            Some(plan(
                Formatter::Rustfmt,
                vec!["rustfmt".into(), "--edition".into(), edition],
                // rustfmt looks for its config from the folder it runs in.
                parent,
                true,
            ))
        }
        "py" | "pyi" => {
            let config_dir = nearest(&dirs, uses_ruff)?;
            let program = dirs
                .iter()
                .map(|dir| dir.join(".venv").join("bin").join("ruff"))
                .find(|candidate| candidate.is_file())
                .map_or_else(
                    || "ruff".into(),
                    |found| found.to_string_lossy().into_owned(),
                );
            Some(plan(
                Formatter::Ruff,
                vec![
                    program,
                    "format".into(),
                    "--force-exclude".into(),
                    path.clone(),
                ],
                config_dir,
                false,
            ))
        }
        "go" => {
            let module_dir = nearest(&dirs, |dir| dir.join("go.mod").is_file())?;
            Some(plan(
                Formatter::Gofmt,
                vec!["gofmt".into(), "-w".into(), path.clone()],
                module_dir,
                false,
            ))
        }
        "sh" | "bash" if mentions_shfmt(root) => Some(plan(
            Formatter::Shfmt,
            vec!["shfmt".into(), "-w".into(), path.clone()],
            root,
            false,
        )),
        _ => None,
    }
}

/// The formatters the root itself configures, for the detection listing.
pub(super) fn configured(root: &Path) -> Vec<&'static str> {
    let mut found = Vec::new();
    if has_any(root, BIOME_CONFIGS) {
        found.push(Formatter::Biome.name());
    }
    if uses_prettier(root) {
        found.push(Formatter::Prettier.name());
    }
    if root.join("Cargo.toml").is_file() {
        found.push(Formatter::Rustfmt.name());
    }
    if uses_ruff(root) {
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

/// The project's own copy of a Node formatter (the nearest
/// `node_modules/.bin`), else its name.
fn node_bin(dirs: &[PathBuf], name: &str) -> String {
    dirs.iter()
        .map(|dir| dir.join("node_modules").join(".bin").join(name))
        .find(|candidate| candidate.exists())
        .map_or_else(
            || name.to_string(),
            |found| found.to_string_lossy().into_owned(),
        )
}

fn uses_prettier(dir: &Path) -> bool {
    if has_any(dir, PRETTIER_CONFIGS) {
        return true;
    }
    let Some(package) = read_small(&dir.join("package.json"))
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    else {
        return false;
    };
    package.get("prettier").is_some()
        || ["dependencies", "devDependencies"].iter().any(|key| {
            package
                .get(*key)
                .and_then(serde_json::Value::as_object)
                .is_some_and(|deps| deps.contains_key("prettier"))
        })
}

fn uses_ruff(dir: &Path) -> bool {
    has_any(dir, RUFF_CONFIGS)
        || read_small(&dir.join("pyproject.toml")).is_some_and(|text| text.contains("[tool.ruff"))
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
