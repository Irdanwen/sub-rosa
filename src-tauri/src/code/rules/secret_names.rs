//! The names of the files the agent of a code run reads only with the
//! person, and only for a model that runs in a TEE (lot C3.5, ADR-0126
//! addenda of 2026-11-07).
//!
//! **Not the council's list.** `path_confinement::SECRET_FILE_PATTERNS`
//! keeps files out of what the council and the review send: there a false
//! positive costs nothing, so it is broad (`secrets.*`, `credentials*`).
//! Here a match refuses a read for most models, so the names are precise:
//!
//! - a file of source code (`secrets.rs`, `credentials_test.go`,
//!   `CredentialStore.kt`) is never a secret by its name;
//! - a prefix stops at a word boundary: `credentials.json` and
//!   `credentials` are, `CredentialStore.kt` and `credentialsprovider` are
//!   not;
//! - an environment file's template (`.env.example`, `.env.local.example`,
//!   `.env.sample`, `.env.template`, `.env.dist`) and a public key
//!   (`id_ed25519.pub`) are not.
//!
//! Every pattern of the council's list is either here or set apart with
//! its reason (`tests::every_pattern_of_the_one_list_is_accounted_for`).
//! The same table is written beside the runtime's plugin
//! (`secret_names.json`), which applies it the same way when the code
//! service cannot answer (`secret_name` in `subrosa_code.py`), held equal
//! by a test that runs both on one corpus.

use std::path::{Component, Path};

/// Whole names, compared without case.
pub const EXACT: &[&str] = &[
    ".env",
    ".envrc",
    ".dev.vars",
    ".npmrc",
    ".pypirc",
    ".netrc",
    ".pgpass",
    ".git-credentials",
    ".credentials",
    ".htpasswd",
    "auth.lock",
    "keychain-db",
];

/// Names that start a file name, then end or meet one of the boundaries
/// given with them: `.env.local`, `.env-prod`, `credentials.json`,
/// `id_rsa_work`, `secrets.yaml` (but not `secret-request-response.json`,
/// a test fixture of this repository: `secrets` takes only a `.`).
pub const PREFIXES: &[(&str, &str)] = &[
    (".env", ".-_"),
    ("credentials", ".-_"),
    ("secrets", "."),
    ("id_rsa", ".-_"),
    ("id_dsa", ".-_"),
    ("id_ecdsa", ".-_"),
    ("id_ed25519", ".-_"),
    ("service-account", ".-_"),
    ("service_account", ".-_"),
];

/// Ends of a file name. One that starts with `.` is an extension; any
/// other must follow a boundary or start the name (`gcp-credentials.json`).
pub const SUFFIXES: &[&str] = &[
    ".env",
    ".pem",
    ".key",
    ".p12",
    ".pfx",
    ".jks",
    ".keystore",
    ".ppk",
    ".tfvars",
    ".tfstate",
    ".tfstate.backup",
    "credentials.json",
    "service-account.json",
];

/// Folders whose every file holds credentials (a public key aside), at
/// any depth, compared without case.
pub const FOLDERS: &[&str] = &[".ssh", ".aws", ".azure", ".gnupg", ".kube", ".docker"];

/// A folder and a file in it, at any depth: `~/.config/gh/hosts.yml`.
pub const FILES_IN: &[(&str, &str)] = &[
    (".config/gh", "hosts.yml"),
    (".config/gcloud", "credentials.db"),
    (".config/gcloud", "access_tokens.db"),
];

/// The ends of a template: names and no values.
pub const TEMPLATE_ENDS: &[&str] = &[".example", ".sample", ".template", ".dist"];

/// Extensions of source code and documents: never a secret by name.
pub const SOURCE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "kt", "kts", "java", "scala",
    "groovy", "py", "pyi", "go", "rb", "swift", "m", "mm", "c", "h", "cc", "cpp", "hpp", "cs",
    "fs", "php", "dart", "lua", "ex", "exs", "erl", "hs", "ml", "clj", "vue", "svelte", "astro",
    "html", "css", "scss", "md", "mdx", "rst", "adoc", "txt", "sql", "graphql", "proto", "snap",
];

/// What makes a word end inside a file name.
const BOUNDARY: &[char] = &['.', '-', '_'];

fn ends_at_boundary(name: &str, prefix: &str, boundary: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|rest| {
        rest.is_empty() || rest.chars().next().is_some_and(|c| boundary.contains(c))
    })
}

fn ends_with_suffix(name: &str, suffix: &str) -> bool {
    if suffix.starts_with('.') {
        return name.ends_with(suffix) && name.len() > suffix.len();
    }
    name.strip_suffix(suffix)
        .is_some_and(|head| head.is_empty() || head.ends_with(BOUNDARY))
}

/// Whether a file name (any case) is a secret's, its folders aside.
#[must_use]
pub fn is_secret_name(name: &str) -> bool {
    let name = name.to_lowercase();
    if name.ends_with(".pub") {
        return false;
    }
    if let Some((_, extension)) = name.rsplit_once('.') {
        if SOURCE_EXTENSIONS.contains(&extension) {
            return false;
        }
    }
    if TEMPLATE_ENDS.iter().any(|end| name.ends_with(end)) {
        return false;
    }
    EXACT.contains(&name.as_str())
        || PREFIXES
            .iter()
            .any(|(prefix, boundary)| ends_at_boundary(&name, prefix, boundary))
        || SUFFIXES
            .iter()
            .any(|suffix| ends_with_suffix(&name, suffix))
}

/// Whether `path` (relative to a project, or absolute) is a secret file:
/// its name, a credential folder on its way, or a known file in a known
/// folder.
#[must_use]
pub fn is_secret_path(path: &Path) -> bool {
    let names: Vec<String> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    let Some(last) = names.last() else {
        return false;
    };
    if names[..names.len() - 1]
        .iter()
        .any(|folder| FOLDERS.contains(&folder.as_str()))
    {
        return !last.ends_with(".pub");
    }
    let joined = names.join("/");
    if FILES_IN
        .iter()
        .any(|(folder, file)| joined.ends_with(&format!("{folder}/{file}")))
    {
        return true;
    }
    is_secret_name(last)
}

/// Whether `path` is a folder whose name makes the files in it secrets: a
/// credential folder (`.ssh`) or a folder on the way to a known file
/// (`.config`, `.config/gh`). Renamed, its files would lose the name that
/// makes them secrets, so the jail's kernel never lets it be renamed,
/// linked, cloned or removed, and the engine takes moving or copying it as
/// reading what it holds (lot C3.5, fourth pass, S1).
#[must_use]
pub fn is_secret_container(path: &Path) -> bool {
    let names: Vec<String> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    let Some(last) = names.last() else {
        return false;
    };
    if FOLDERS.contains(&last.as_str()) {
        return true;
    }
    let joined = names.join("/");
    container_chains()
        .iter()
        .any(|chain| joined == *chain || joined.ends_with(&format!("/{chain}")))
}

/// The folders on the way to each [`FILES_IN`] file: `.config`,
/// `.config/gh`, `.config/gcloud`.
fn container_chains() -> Vec<String> {
    let mut chains: Vec<String> = Vec::new();
    for (folder, _) in FILES_IN {
        let parts: Vec<&str> = folder.split('/').collect();
        for end in 1..=parts.len() {
            let chain = parts[..end].join("/");
            if !chains.contains(&chain) {
                chains.push(chain);
            }
        }
    }
    chains
}

/// A name written as a case-blind regex (`.env` is `\.[eE][nN][vV]`): the
/// kernel compares paths with their case, the file systems of macOS do not.
fn blind(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            out.push('[');
            out.push(c.to_ascii_lowercase());
            out.push(c.to_ascii_uppercase());
            out.push(']');
        } else if ".+*?()[]{}^$|\\".contains(c) {
            out.push('\\');
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

/// How a secret file of the table is written, for taking its secret values
/// (lot C3.5, sixth pass, D1a): decided from the same names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `KEY=value`, `export KEY="value"`, quoted values over several lines.
    Dotenv,
    /// `[section]` then `key = value` (`.aws/credentials`, `.pypirc`,
    /// `*.tfvars`, `*.toml`).
    Ini,
    /// `.npmrc`, `.yarnrc`: `//host/:_authToken=…`, `_auth`, `_password`.
    Npmrc,
    /// `.netrc`: `machine … login … password …`.
    Netrc,
    /// `.pgpass`: `host:port:database:user:password`.
    Pgpass,
    /// `.git-credentials`: one URL with its password per line.
    UrlLines,
    /// `.htpasswd`: `user:hash`.
    Htpasswd,
    /// JSON (`credentials.json`, a service account, `.docker/config.json`,
    /// `*.tfstate`).
    Json,
    /// YAML (`secrets.yaml`, a kubeconfig, `.config/gh/hosts.yml`).
    Yaml,
    /// A key in PEM or PuTTY text: its body.
    Pem,
    /// A binary store (`*.p12`, `*.jks`, `keychain-db`): no text to take.
    Binary,
    /// A name that says no format (`.credentials`, `secrets`): read as its
    /// content says (INI with a `[section]`, dotenv with `KEY=value`, YAML
    /// with `key: value`), else tokens of high entropy.
    Sniff,
    /// A database (`credentials.db` of gcloud, SQLite): the tokens of high
    /// entropy among its printable strings; never read as text.
    Strings,
    /// None of these: tokens of high entropy only, and the log says so.
    Unknown,
}

/// The format of the secret file at `path` (its name, or the folder it is
/// in).
#[must_use]
pub fn format_of(path: &Path) -> Format {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let folders: Vec<String> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    let within = |folder: &str| folders.iter().rev().skip(1).any(|f| f == folder);
    let extension = name.rsplit_once('.').map(|(_, ext)| ext.to_string());
    match name.as_str() {
        ".npmrc" | ".yarnrc" => return Format::Npmrc,
        ".netrc" => return Format::Netrc,
        ".pgpass" => return Format::Pgpass,
        ".git-credentials" => return Format::UrlLines,
        ".htpasswd" => return Format::Htpasswd,
        ".pypirc" => return Format::Ini,
        "keychain-db" | "auth.lock" => return Format::Binary,
        ".credentials" | "secrets" => return Format::Sniff,
        _ => {}
    }
    if within(".aws") {
        return Format::Ini;
    }
    if within(".kube") && extension.is_none() {
        return Format::Yaml;
    }
    if name.starts_with("id_rsa")
        || name.starts_with("id_dsa")
        || name.starts_with("id_ecdsa")
        || name.starts_with("id_ed25519")
    {
        return Format::Pem;
    }
    match extension.as_deref() {
        Some("json" | "tfstate") => return Format::Json,
        Some("backup") if name.ends_with(".tfstate.backup") => return Format::Json,
        Some("yaml" | "yml") => return Format::Yaml,
        Some("pem" | "key" | "ppk" | "crt") => return Format::Pem,
        Some("p12" | "pfx" | "jks" | "keystore") => return Format::Binary,
        Some("db" | "sqlite" | "sqlite3") => return Format::Strings,
        Some("tfvars" | "toml" | "ini" | "cfg" | "conf" | "properties") => return Format::Ini,
        _ => {}
    }
    if name.starts_with(".env") || name.ends_with(".env") || name == ".envrc" || name == ".dev.vars"
    {
        return Format::Dotenv;
    }
    if name == "credentials" || name.starts_with("credentials.") {
        return Format::Ini;
    }
    Format::Unknown
}

/// The same table as the jail's kernel reads it (ADR-0126 and ADR-0140,
/// addenda of 2026-11-09): regexes over a whole path, for SBPL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KernelFilters {
    /// A path any of them matches is a secret's...
    pub secret: Vec<String>,
    /// ...unless one of these matches (a public key, anywhere)...
    pub public: Vec<String>,
    /// ...or one of these matches outside a credential folder (source code,
    /// a template).
    pub plain: Vec<String>,
    /// A path inside a credential folder.
    pub folders: Vec<String>,
    /// A folder whose name makes its files secrets
    /// ([`is_secret_container`]): never renamed, linked, cloned or removed.
    pub containers: Vec<String>,
}

/// The agent's table as regexes over a path (`/` separated, any case):
/// a path is a secret's when a `secret` filter matches, no `public` one
/// does, and no `plain` one does unless it is in a credential folder. Held
/// equal to [`is_secret_path`] by a test, and run under the real kernel by
/// another.
#[must_use]
pub fn kernel_filters() -> KernelFilters {
    let boundary = "[._-]";
    let exact = EXACT
        .iter()
        .map(|name| blind(name))
        .collect::<Vec<_>>()
        .join("|");
    let mut secret = vec![format!("/({exact})$")];
    for (prefix, ends) in PREFIXES {
        // `-` last in a class: a character, not a range.
        let mut class: String = ends.chars().filter(|c| *c != '-').collect();
        if ends.contains('-') {
            class.push('-');
        }
        let ends = class;
        secret.push(format!("/{}([{ends}][^/]*)?$", blind(prefix)));
    }
    for suffix in SUFFIXES {
        if suffix.starts_with('.') {
            secret.push(format!("/[^/]+{}$", blind(suffix)));
        } else {
            secret.push(format!("/({0}|[^/]*{boundary}{0})$", blind(suffix)));
        }
    }
    let folders = vec![format!(
        "/({})/",
        FOLDERS
            .iter()
            .map(|f| blind(f))
            .collect::<Vec<_>>()
            .join("|")
    )];
    secret.extend(folders.iter().cloned());
    for (folder, file) in FILES_IN {
        secret.push(format!("/{}/{}$", blind(folder), blind(file)));
    }
    let sources = SOURCE_EXTENSIONS
        .iter()
        .map(|e| blind(e))
        .collect::<Vec<_>>()
        .join("|");
    let templates = TEMPLATE_ENDS
        .iter()
        .map(|e| blind(e))
        .collect::<Vec<_>>()
        .join("|");
    let mut containers = vec![format!(
        "/({})$",
        FOLDERS
            .iter()
            .map(|f| blind(f))
            .collect::<Vec<_>>()
            .join("|")
    )];
    for chain in container_chains() {
        containers.push(format!("/{}$", blind(&chain)));
    }
    KernelFilters {
        secret,
        public: vec![format!("{}$", blind(".pub"))],
        plain: vec![format!("/[^/]*\\.({sources})$"), format!("({templates})$")],
        folders,
        containers,
    }
}

/// The table as the runtime's plugin reads it (`secret_names.json`).
#[must_use]
pub fn table_json() -> String {
    serde_json::json!({
        "exact": EXACT,
        "prefixes": PREFIXES.iter().map(|(prefix, boundary)| [prefix, boundary]).collect::<Vec<_>>(),
        "suffixes": SUFFIXES,
        "folders": FOLDERS,
        "files_in": FILES_IN.iter().map(|(folder, file)| [folder, file]).collect::<Vec<_>>(),
        "template_ends": TEMPLATE_ENDS,
        "source_extensions": SOURCE_EXTENSIONS,
        "boundary": BOUNDARY.iter().collect::<String>(),
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One example per pattern of the council's list, and whether the
    /// agent's list takes it; a pattern left out says why.
    const ONE_LIST: &[(&str, &str, bool)] = &[
        (".env", ".env", true),
        (".env.*", ".env.production", true),
        (".env-*", ".env-prod", true),
        ("*.env", "prod.env", true),
        // direnv's file, a shell script that sets the environment (C3.3,
        // second pass; already a secret's name for the agent).
        (".envrc", ".envrc", true),
        ("*.pem", "server.pem", true),
        ("*.key", "server.key", true),
        ("*.p12", "x.p12", true),
        ("*.pfx", "x.pfx", true),
        ("*.jks", "x.jks", true),
        ("*.keystore", "release.keystore", true),
        ("*.ppk", "x.ppk", true),
        ("id_rsa*", "id_rsa", true),
        ("id_dsa*", "id_dsa", true),
        ("id_ecdsa*", "id_ecdsa_work", true),
        ("id_ed25519*", "id_ed25519", true),
        (".npmrc", ".npmrc", true),
        (".pypirc", ".pypirc", true),
        (".netrc", ".netrc", true),
        (".pgpass", ".pgpass", true),
        (".git-credentials", ".git-credentials", true),
        (".credentials", ".credentials", true),
        ("credentials*", "credentials.yml", true),
        // `credentials*` without a boundary takes code: set apart.
        ("credentials*", "CredentialStore.kt", false),
        ("*credentials.json", "gcp-credentials.json", true),
        ("*service-account.json", "my-service-account.json", true),
        ("secrets", "secrets", true),
        ("secrets.*", "secrets.yaml", true),
        // `secrets.*` takes code: set apart.
        ("secrets.*", "secrets.rs", false),
        ("auth.lock", "auth.lock", true),
        ("keychain-db", "keychain-db", true),
        ("*.tfvars", "prod.tfvars", true),
        (".htpasswd", ".htpasswd", true),
    ];

    #[test]
    fn every_pattern_of_the_one_list_is_accounted_for() {
        for pattern in crate::path_confinement::SECRET_FILE_PATTERNS {
            assert!(
                ONE_LIST.iter().any(|(p, _, _)| p == pattern),
                "{pattern} is neither taken nor set apart"
            );
        }
        for (pattern, example, taken) in ONE_LIST {
            assert_eq!(is_secret_name(example), *taken, "{pattern}: {example}");
        }
    }

    /// The kernel's filters say what the names say, on one corpus of paths.
    #[test]
    fn the_kernels_filters_say_what_the_names_say() {
        let filters = kernel_filters();
        let compile = |patterns: &[String]| -> Vec<regex::Regex> {
            patterns
                .iter()
                .map(|p| regex::Regex::new(p).unwrap())
                .collect()
        };
        let (secret, public, plain, folders) = (
            compile(&filters.secret),
            compile(&filters.public),
            compile(&filters.plain),
            compile(&filters.folders),
        );
        let any = |set: &[regex::Regex], path: &str| set.iter().any(|r| r.is_match(path));
        let mut corpus: Vec<String> = Vec::new();
        for name in [
            ".env",
            ".ENV",
            ".env.local",
            ".Env.Production",
            ".env_test",
            ".env-prod",
            ".envrc",
            ".dev.vars",
            ".npmrc",
            ".netrc",
            ".pgpass",
            ".pypirc",
            ".git-credentials",
            ".htpasswd",
            "auth.lock",
            "keychain-db",
            "credentials",
            "credentials.json",
            "credentials-prod.yml",
            "Credentials.JSON",
            "CredentialStore.kt",
            "credentialsprovider",
            "credentials_test.go",
            "secrets",
            "secrets.yaml",
            "secrets.enc.yaml",
            "secrets.rs",
            "secret.yaml",
            "secret-request-response.json",
            "secrets-manager.json",
            "id_rsa",
            "id_rsa.pub",
            "id_ed25519",
            "id_ed25519_work",
            "ID_ECDSA",
            "id_dsa.old",
            "server.key",
            "x.KEY",
            "cert.pem",
            "a.p12",
            "a.pfx",
            "a.jks",
            "release.keystore",
            "a.ppk",
            "prod.tfvars",
            "terraform.tfstate",
            "terraform.tfstate.backup",
            "prod.env",
            "gcp-credentials.json",
            "mycredentials.json",
            "my-service-account.json",
            "service-account.json",
            "service_account_key.json",
            ".env.example",
            ".env.local.example",
            ".env.sample",
            ".env.template",
            ".env.dist",
            "README.md",
            "main.rs",
            "monkey.json",
            "keyboard.ts",
            "process.env.ts",
            "environment.ts",
            ".envoy",
            "x.env.ts",
            "key",
            "pem",
        ] {
            corpus.push(name.to_string());
            corpus.push(format!("src/{name}"));
            corpus.push(format!(".ssh/{name}"));
            corpus.push(format!("a/.AWS/b/{name}"));
        }
        for path in [
            ".config/gh/hosts.yml",
            "x/.Config/GH/Hosts.YML",
            ".config/gh/config.yml",
            ".config/gcloud/credentials.db",
            ".docker/config.json",
            ".kube/config",
            "sshx/id",
        ] {
            corpus.push(path.to_string());
        }
        for relative in &corpus {
            let path = format!("/Users/u/project/{relative}");
            let kernel = any(&secret, &path)
                && !any(&public, &path)
                && (!any(&plain, &path) || any(&folders, &path));
            assert_eq!(kernel, is_secret_path(Path::new(relative)), "{relative}");
        }
    }

    /// Lot C3.5, fourth pass (S1): the folders the kernel never lets be
    /// renamed are the ones the names say, and no other.
    #[test]
    fn the_kernel_holds_the_folders_whose_name_makes_secrets() {
        let containers: Vec<regex::Regex> = kernel_filters()
            .containers
            .iter()
            .map(|p| regex::Regex::new(p).unwrap())
            .collect();
        for (path, held) in [
            (".ssh", true),
            ("a/.SSH", true),
            (".aws", true),
            (".kube", true),
            (".docker", true),
            (".gnupg", true),
            (".azure", true),
            (".config", true),
            ("x/.config/gh", true),
            (".config/GCloud", true),
            (".ssh/keys", false),
            ("ssh", false),
            (".sshx", false),
            ("config", false),
            (".config/nvim", false),
            ("src", false),
            ("gh", false),
        ] {
            assert_eq!(is_secret_container(Path::new(path)), held, "{path}");
            let kernel = containers
                .iter()
                .any(|r| r.is_match(&format!("/Users/u/project/{path}")));
            assert_eq!(kernel, held, "kernel: {path}");
        }
    }

    /// Lot C3.5, sixth pass (D1a): every kind of name of the table has
    /// its format, the extraction reads it as written.
    #[test]
    fn every_name_of_the_table_has_its_format() {
        for (path, format) in [
            (".env", Format::Dotenv),
            ("config/.env.local", Format::Dotenv),
            ("prod.env", Format::Dotenv),
            (".envrc", Format::Dotenv),
            (".dev.vars", Format::Dotenv),
            (".npmrc", Format::Npmrc),
            (".netrc", Format::Netrc),
            (".pgpass", Format::Pgpass),
            (".git-credentials", Format::UrlLines),
            (".htpasswd", Format::Htpasswd),
            (".pypirc", Format::Ini),
            ("home/.aws/credentials", Format::Ini),
            ("home/.aws/config", Format::Ini),
            ("credentials", Format::Ini),
            ("prod.tfvars", Format::Ini),
            ("secrets.toml", Format::Ini),
            ("credentials.json", Format::Json),
            ("gcp-credentials.json", Format::Json),
            ("service-account.json", Format::Json),
            ("home/.docker/config.json", Format::Json),
            ("terraform.tfstate", Format::Json),
            ("terraform.tfstate.backup", Format::Json),
            ("secrets.yaml", Format::Yaml),
            ("home/.kube/config", Format::Yaml),
            ("home/.config/gh/hosts.yml", Format::Yaml),
            ("server.key", Format::Pem),
            ("cert.pem", Format::Pem),
            ("id_ed25519", Format::Pem),
            ("home/.ssh/id_rsa_work", Format::Pem),
            ("x.ppk", Format::Pem),
            ("a.p12", Format::Binary),
            ("release.keystore", Format::Binary),
            ("keychain-db", Format::Binary),
            ("secrets", Format::Sniff),
            (".credentials", Format::Sniff),
            ("home/.config/gcloud/credentials.db", Format::Strings),
            ("home/.config/gcloud/access_tokens.db", Format::Strings),
        ] {
            assert!(
                is_secret_path(Path::new(path)) || path == "home/.aws/config",
                "{path} is a secret"
            );
            assert_eq!(format_of(Path::new(path)), format, "{path}");
        }
    }

    #[test]
    fn names_are_precise() {
        for secret in [
            ".env",
            ".ENV",
            ".env.local",
            ".Env.Production",
            ".env_test",
            ".envrc",
            ".dev.vars",
            "terraform.tfstate",
            "terraform.tfstate.backup",
            "credentials",
            "credentials.json",
            "secrets.toml",
            "secrets.enc.yaml",
            "id_ed25519",
            "prod.env",
        ] {
            assert!(is_secret_name(secret), "{secret}");
        }
        for plain in [
            "secrets.rs",
            "secrets.ts",
            "secrets.py",
            "secrets.go",
            "secrets_tests.rs",
            "CredentialStore.kt",
            "CredentialsProvider.java",
            "credentialstore.kt",
            "credentialsprovider",
            "secretary.txt",
            "secret.yaml",
            "secret-request-response.json",
            "secrets-manager.json",
            "environment.ts",
            ".env.example",
            ".env.local.example",
            ".env.sample",
            ".env.template",
            ".env.dist",
            "id_ed25519.pub",
            "monkey.json",
            "keyboard.json",
            "process.env.ts",
        ] {
            assert!(!is_secret_name(plain), "{plain}");
        }
        for path in [
            ".ssh/config",
            "home/.SSH/id_work",
            ".aws/credentials",
            ".kube/config",
            ".docker/config.json",
            "home/.config/gh/hosts.yml",
        ] {
            assert!(is_secret_path(Path::new(path)), "{path}");
        }
        assert!(!is_secret_path(Path::new(".ssh/id_ed25519.pub")));
        assert!(!is_secret_path(Path::new("src/code/rules/secrets.rs")));
    }
}
