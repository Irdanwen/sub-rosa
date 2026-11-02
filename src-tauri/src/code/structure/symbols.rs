//! Definitions read from the syntax tree (lot C1.5): `symbols` for a file,
//! `find_symbol` across the folder. No language server: tree-sitter alone,
//! so it is instant and works in a folder that does not build. What counts
//! as a definition is a table of node kinds per language, below.

use ast_grep_core::tree_sitter::LanguageExt as _;
use serde::Serialize;
use serde_json::{json, Value};

use super::lang::{self, Lang};
use super::search::bad;
use super::walk::{self, Deadline, Folder};
use crate::domain::types::AppError;

const MAX_SYMBOLS: usize = 500;
const MAX_FOUND: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Symbol {
    pub name: String,
    pub kind: &'static str,
    pub start_line: usize,
    pub end_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
}

/// The kind of definition a node is in `lang`, and the field naming it.
fn definition(lang: Lang, kind: &str) -> Option<(&'static str, &'static str)> {
    let found = match lang {
        Lang::Rust => match kind {
            "function_item" | "function_signature_item" => ("function", "name"),
            "struct_item" => ("struct", "name"),
            "enum_item" => ("enum", "name"),
            "union_item" => ("union", "name"),
            "trait_item" => ("trait", "name"),
            "impl_item" => ("impl", "type"),
            "mod_item" => ("module", "name"),
            "const_item" => ("constant", "name"),
            "static_item" => ("static", "name"),
            "type_item" => ("type", "name"),
            "macro_definition" => ("macro", "name"),
            _ => return None,
        },
        Lang::TypeScript | Lang::Tsx | Lang::JavaScript => match kind {
            "function_declaration" | "generator_function_declaration" => ("function", "name"),
            "class_declaration" | "abstract_class_declaration" => ("class", "name"),
            "interface_declaration" => ("interface", "name"),
            "type_alias_declaration" => ("type", "name"),
            "enum_declaration" => ("enum", "name"),
            "internal_module" | "module" => ("namespace", "name"),
            "method_definition" | "method_signature" | "abstract_method_signature" => {
                ("method", "name")
            }
            "variable_declarator" => ("variable", "name"),
            _ => return None,
        },
        Lang::Python => match kind {
            "function_definition" => ("function", "name"),
            "class_definition" => ("class", "name"),
            _ => return None,
        },
        Lang::Go => match kind {
            "function_declaration" => ("function", "name"),
            "method_declaration" => ("method", "name"),
            "type_spec" => ("type", "name"),
            _ => return None,
        },
        Lang::Bash => match kind {
            "function_definition" => ("function", "name"),
            _ => return None,
        },
        Lang::Json | Lang::Css | Lang::Html => return None,
    };
    Some(found)
}

/// Whether a language has definitions at all.
fn has_definitions(lang: Lang) -> bool {
    !matches!(lang, Lang::Json | Lang::Css | Lang::Html)
}

type Node<'r> =
    ast_grep_core::Node<'r, ast_grep_core::tree_sitter::StrDoc<ast_grep_language::SupportLang>>;

/// A JavaScript or TypeScript variable counts when it holds a function, or
/// when it is declared at the top of the module.
fn variable_kind(node: &Node<'_>) -> Option<&'static str> {
    if let Some(value) = node.field("value") {
        if matches!(
            value.kind().as_ref(),
            "arrow_function" | "function_expression" | "function" | "generator_function"
        ) {
            return Some("function");
        }
    }
    let declaration = node.parent()?;
    let mut above = declaration.parent()?;
    if above.kind() == "export_statement" {
        above = above.parent()?;
    }
    (above.kind() == "program").then_some("variable")
}

fn name_of(lang: Lang, node: &Node<'_>, field: &str) -> Option<String> {
    let named = node.field(field)?;
    let mut name = named.text().trim().to_string();
    if lang == Lang::Rust && node.kind() == "impl_item" {
        if let Some(trait_name) = node.field("trait") {
            name = format!("{} for {name}", trait_name.text().trim());
        }
    }
    (!name.is_empty() && name.len() <= 200).then_some(name)
}

/// Every definition of `source`, in order.
#[must_use]
pub fn definitions(lang: Lang, source: &str) -> Vec<Symbol> {
    if !has_definitions(lang) {
        return Vec::new();
    }
    let grep = lang.support().ast_grep(source);
    let mut out = Vec::new();
    for node in grep.root().dfs() {
        let Some((mut kind, field)) = definition(lang, &node.kind()) else {
            continue;
        };
        if kind == "variable" {
            let Some(found) = variable_kind(&node) else {
                continue;
            };
            kind = found;
        }
        let Some(name) = name_of(lang, &node, field) else {
            continue;
        };
        let container = node.ancestors().find_map(|above| {
            let (above_kind, above_field) = definition(lang, &above.kind())?;
            if matches!(above_kind, "variable" | "function" | "method") && lang != Lang::Python {
                return None;
            }
            name_of(lang, &above, above_field)
        });
        if lang == Lang::Python && kind == "function" {
            let in_class = node
                .ancestors()
                .find(|above| {
                    matches!(
                        above.kind().as_ref(),
                        "class_definition" | "function_definition"
                    )
                })
                .is_some_and(|above| above.kind() == "class_definition");
            if in_class {
                kind = "method";
            }
        }
        out.push(Symbol {
            name,
            kind,
            start_line: node.start_pos().line() + 1,
            end_line: node.end_pos().line() + 1,
            container,
        });
        if out.len() >= MAX_SYMBOLS {
            break;
        }
    }
    out
}

/// `symbols(path)`: the definitions of one file of the folder.
pub fn symbols(folder: &Folder, path: &str) -> Result<Value, AppError> {
    let relative = walk::relative_to(folder.path(), path)?;
    if folder.ignored(&relative)? {
        return Err(bad(
            "code_structure_ignored",
            "That file is ignored by the folder's .gitignore; the structural tools leave it out.",
        ));
    }
    let Some(lang) = Lang::from_path(&relative) else {
        return Err(bad(
            "code_structure_language",
            format!(
                "{} is not in a language the structural tools read ({}).",
                relative.display(),
                lang::known_names()
            ),
        ));
    };
    let Some(source) = folder.read(&relative)? else {
        return Err(bad(
            "code_structure_unreadable",
            "That file is too large or not UTF-8 text.",
        ));
    };
    let symbols = definitions(lang, &source);
    Ok(json!({
        "path": relative.to_string_lossy(),
        "language": lang.name(),
        "capped": symbols.len() >= MAX_SYMBOLS,
        "symbols": symbols,
    }))
}

#[derive(Serialize)]
struct Found {
    file: String,
    #[serde(flatten)]
    symbol: Symbol,
}

/// `find_symbol(name)`: where `name` is defined in the folder.
pub fn find_symbol(
    folder: &Folder,
    name: &str,
    language: Option<&str>,
    path_glob: Option<&str>,
    deadline: Deadline,
) -> Result<Value, AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(bad("code_structure_name", "The name is empty."));
    }
    let langs: Vec<Lang> = match language.map(str::trim).filter(|l| !l.is_empty()) {
        Some(given) => Lang::from_name(given)
            .ok_or_else(|| {
                bad(
                    "code_structure_language",
                    format!(
                        "Unknown language \"{given}\". Known: {}.",
                        lang::known_names()
                    ),
                )
            })?
            .family()
            .to_vec(),
        None => lang::ALL
            .iter()
            .copied()
            .filter(|l| has_definitions(*l))
            .collect(),
    };
    let glob = walk::glob(path_glob)?;
    let _one = super::search::one_at_a_time(folder.path())?;
    let listing = folder.files(&langs, glob.as_ref(), deadline);
    let mut found = Vec::new();
    let mut capped = false;
    let mut timed_out = listing.truncated;
    'files: for entry in &listing.files {
        if deadline.passed() {
            timed_out = true;
            break;
        }
        let Ok(Some(source)) = folder.read(&entry.relative) else {
            continue;
        };
        if !source.contains(name) {
            continue;
        }
        for symbol in definitions(entry.lang, &source) {
            let bare = symbol.name.rsplit("for ").next().unwrap_or(&symbol.name);
            if symbol.name != name && bare != name {
                continue;
            }
            if found.len() >= MAX_FOUND {
                capped = true;
                break 'files;
            }
            found.push(Found {
                file: entry.relative.to_string_lossy().into_owned(),
                symbol,
            });
        }
    }
    Ok(json!({
        "name": name,
        "definitions": found,
        "files_searched": listing.files.len(),
        "capped": capped,
        "truncated_walk": timed_out,
    }))
}
