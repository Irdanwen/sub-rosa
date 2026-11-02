//! The languages the structural tools know, and how a file names one.
//!
//! Only these grammars are compiled in (`ast-grep-language` with its
//! per-language features, see `Cargo.toml`): every other language of that
//! crate panics when asked to parse, so nothing outside this module ever
//! builds a [`SupportLang`] itself.

use std::path::Path;

use ast_grep_language::SupportLang;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    TypeScript,
    Tsx,
    JavaScript,
    Rust,
    Python,
    Go,
    Json,
    Css,
    Html,
    Bash,
}

pub const ALL: &[Lang] = &[
    Lang::TypeScript,
    Lang::Tsx,
    Lang::JavaScript,
    Lang::Rust,
    Lang::Python,
    Lang::Go,
    Lang::Json,
    Lang::Css,
    Lang::Html,
    Lang::Bash,
];

impl Lang {
    /// The name the tools take and answer with.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::JavaScript => "javascript",
            Self::Rust => "rust",
            Self::Python => "python",
            Self::Go => "go",
            Self::Json => "json",
            Self::Css => "css",
            Self::Html => "html",
            Self::Bash => "bash",
        }
    }

    /// A language as a model is likely to name it.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "typescript" | "ts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "javascript" | "js" | "jsx" | "node" => Self::JavaScript,
            "rust" | "rs" => Self::Rust,
            "python" | "py" => Self::Python,
            "go" | "golang" => Self::Go,
            "json" => Self::Json,
            "css" => Self::Css,
            "html" | "htm" => Self::Html,
            "bash" | "sh" | "shell" | "zsh" => Self::Bash,
            _ => return None,
        })
    }

    fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::TypeScript => &["ts", "mts", "cts"],
            Self::Tsx => &["tsx"],
            Self::JavaScript => &["js", "mjs", "cjs", "jsx"],
            Self::Rust => &["rs"],
            Self::Python => &["py", "pyi"],
            Self::Go => &["go"],
            Self::Json => &["json"],
            Self::Css => &["css"],
            Self::Html => &["html", "htm"],
            Self::Bash => &["sh", "bash"],
        }
    }

    /// The language of a file, by its extension. `None` for every other
    /// file: the veto lets it through and the searches skip it.
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        ALL.iter()
            .copied()
            .find(|lang| lang.extensions().contains(&extension.as_str()))
    }

    /// The grammars a search in this language covers: TypeScript's covers
    /// `.tsx` files too (with their own grammar), the way a person means it.
    #[must_use]
    pub fn family(self) -> &'static [Self] {
        match self {
            Self::TypeScript => &[Self::TypeScript, Self::Tsx],
            Self::Tsx => &[Self::Tsx],
            Self::JavaScript => &[Self::JavaScript],
            Self::Rust => &[Self::Rust],
            Self::Python => &[Self::Python],
            Self::Go => &[Self::Go],
            Self::Json => &[Self::Json],
            Self::Css => &[Self::Css],
            Self::Html => &[Self::Html],
            Self::Bash => &[Self::Bash],
        }
    }

    pub(super) fn support(self) -> SupportLang {
        match self {
            Self::TypeScript => SupportLang::TypeScript,
            Self::Tsx => SupportLang::Tsx,
            Self::JavaScript => SupportLang::JavaScript,
            Self::Rust => SupportLang::Rust,
            Self::Python => SupportLang::Python,
            Self::Go => SupportLang::Go,
            Self::Json => SupportLang::Json,
            Self::Css => SupportLang::Css,
            Self::Html => SupportLang::Html,
            Self::Bash => SupportLang::Bash,
        }
    }
}

/// The names [`Lang::from_name`] answers to, for an error message.
#[must_use]
pub fn known_names() -> String {
    ALL.iter()
        .map(|lang| lang.name())
        .collect::<Vec<_>>()
        .join(", ")
}
