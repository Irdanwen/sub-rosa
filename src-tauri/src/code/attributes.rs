//! Which files of a repository go through a filter driver (Git LFS, for
//! one), read by the app itself (ADR-0124, addendum of 2026-10-31).
//!
//! Views of the repository read attributes from the empty tree, so git's own
//! `check-attr` there answers `unspecified` for every file: it cannot say
//! which files the person's git would run through a filter. The app reads
//! the attributes files instead, through descriptors (no link at any level,
//! regular files only), and never runs anything: the working tree's
//! `.gitattributes` from the top of the repository down to the file's
//! folder, then the repository's `info/attributes`, later lines and deeper
//! files winning as in git. Macros (`[attr]name ...`) defined in those files
//! are expanded. The person's global attributes file is not read: a filter
//! that only it names is not seen here.
//!
//! A filtered file is not put back by the legacy review (its content in the
//! repository is what the filter made of it, a pointer for LFS), and the
//! council's evidence names it rather than diffing a pointer against the
//! real file.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use crate::code::confined::Root;
use crate::code::repo_git::Location;

/// What a line says of the `filter` attribute.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Filter {
    Set(String),
    Unset,
    Unspecified,
}

#[derive(Clone, Debug)]
struct Line {
    pattern: String,
    filter: Filter,
}

/// The attribute lines of one file, with the macros they use expanded.
fn parse(text: &str, macros: &mut BTreeMap<String, Vec<String>>) -> Vec<Line> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut tokens = line.split_whitespace();
        let Some(pattern) = tokens.next() else {
            continue;
        };
        let attrs: Vec<String> = tokens.map(str::to_string).collect();
        if let Some(name) = pattern.strip_prefix("[attr]") {
            macros.insert(name.to_string(), attrs);
            continue;
        }
        let mut filter = None;
        let mut pending = attrs;
        let mut expanded = 0;
        while let Some(token) = pending.first().cloned() {
            pending.remove(0);
            if let Some(body) = macros.get(&token) {
                // A macro stands for its attributes (bounded: a macro that
                // names itself cannot loop for ever).
                expanded += 1;
                if expanded < 64 {
                    pending.splice(0..0, body.iter().cloned());
                }
                continue;
            }
            if let Some(value) = token.strip_prefix("filter=") {
                filter = Some(Filter::Set(value.to_string()));
            } else if token == "-filter" {
                filter = Some(Filter::Unset);
            } else if token == "!filter" {
                filter = Some(Filter::Unspecified);
            }
        }
        if let Some(filter) = filter {
            lines.push(Line {
                pattern: pattern.to_string(),
                filter,
            });
        }
    }
    lines
}

/// Glob matching as git's `wildmatch` with `WM_PATHNAME`: `*` and `?` never
/// cross a `/`, a `**` bounded by slashes crosses any number of folders,
/// `[...]` is a class (`!` or `^` negates it), `\` escapes.
fn wildmatch(pattern: &[u8], text: &[u8]) -> bool {
    let Some((&first, rest)) = pattern.split_first() else {
        return text.is_empty();
    };
    match first {
        b'*' if rest.first() == Some(&b'*') => {
            let after = &rest[1..];
            match after.split_first() {
                // `**` at the end: anything, slashes included.
                None => true,
                // `**/`: zero or more whole folders.
                Some((b'/', tail)) => {
                    if wildmatch(tail, text) {
                        return true;
                    }
                    text.iter()
                        .enumerate()
                        .filter(|(_, byte)| **byte == b'/')
                        .any(|(at, _)| wildmatch(tail, &text[at + 1..]))
                }
                // `**` inside a name: as a single `*`.
                Some(_) => wildmatch(&pattern[1..], text),
            }
        }
        b'*' => {
            let mut at = 0;
            loop {
                if wildmatch(rest, &text[at..]) {
                    return true;
                }
                if at >= text.len() || text[at] == b'/' {
                    return false;
                }
                at += 1;
            }
        }
        b'?' => text
            .split_first()
            .is_some_and(|(&byte, tail)| byte != b'/' && wildmatch(rest, tail)),
        b'[' => {
            let Some((&byte, tail)) = text.split_first() else {
                return false;
            };
            if byte == b'/' {
                return false;
            }
            let mut class = rest;
            let negated = matches!(class.first(), Some(b'!' | b'^'));
            if negated {
                class = &class[1..];
            }
            let mut matched = false;
            let mut index = 0;
            let mut closed = None;
            while index < class.len() {
                let current = class[index];
                if current == b']' && index > 0 {
                    closed = Some(index);
                    break;
                }
                if index + 2 < class.len() && class[index + 1] == b'-' && class[index + 2] != b']' {
                    if (current..=class[index + 2]).contains(&byte) {
                        matched = true;
                    }
                    index += 3;
                } else {
                    if current == byte {
                        matched = true;
                    }
                    index += 1;
                }
            }
            match closed {
                Some(end) => matched != negated && wildmatch(&class[end + 1..], tail),
                // No closing bracket: the `[` is a plain character.
                None => byte == b'[' && wildmatch(rest, tail),
            }
        }
        b'\\' if !rest.is_empty() => text
            .split_first()
            .is_some_and(|(&byte, tail)| byte == rest[0] && wildmatch(&rest[1..], tail)),
        _ => text
            .split_first()
            .is_some_and(|(&byte, tail)| byte == first && wildmatch(rest, tail)),
    }
}

/// Whether `pattern`, from an attributes file in the folder `base` (relative
/// to the repository's top, `""` at the top), matches `path` (relative to
/// the top). As in git: a pattern without a slash matches the file's name
/// at any depth below `base`; one with a slash is anchored at `base`.
fn matches(pattern: &str, base: &str, path: &str) -> bool {
    let below = if base.is_empty() {
        path
    } else {
        match path
            .strip_prefix(base)
            .and_then(|rest| rest.strip_prefix('/'))
        {
            Some(rest) => rest,
            None => return false,
        }
    };
    let pattern = pattern.strip_suffix('/').unwrap_or(pattern);
    if pattern.contains('/') {
        let anchored = pattern.strip_prefix('/').unwrap_or(pattern);
        wildmatch(anchored.as_bytes(), below.as_bytes())
    } else {
        let name = below.rsplit('/').next().unwrap_or(below);
        wildmatch(pattern.as_bytes(), name.as_bytes())
    }
}

/// The attributes files that apply in a repository, read once each.
pub struct Attributes {
    top: Option<Root>,
    info: Vec<Line>,
    macros: BTreeMap<String, Vec<String>>,
    /// The lines of each folder's `.gitattributes`, by folder (relative to
    /// the top, `""` for the top).
    folders: HashMap<String, Vec<Line>>,
    /// The granted folder, relative to the top (`""` when it is the top).
    prefix: String,
}

impl Attributes {
    /// The attributes of the repository at `location`, for names given
    /// relative to `folder` (the granted folder, inside it).
    #[must_use]
    pub fn of(location: &Location, folder: &Path) -> Self {
        let top = Root::open(&location.toplevel).ok();
        let mut macros = BTreeMap::new();
        // The top's `.gitattributes` defines macros before anything uses
        // them; read it first.
        let mut folders = HashMap::new();
        if let Some(text) = top
            .as_ref()
            .and_then(|top| top.read(".gitattributes", 1024 * 1024))
        {
            let lines = parse(&String::from_utf8_lossy(&text), &mut macros);
            folders.insert(String::new(), lines);
        }
        let info = crate::code::repo_git::common_file(location, "info/attributes")
            .map(|text| parse(&String::from_utf8_lossy(&text), &mut macros))
            .unwrap_or_default();
        let prefix = std::fs::canonicalize(folder)
            .ok()
            .and_then(|folder| {
                folder
                    .strip_prefix(&location.toplevel)
                    .ok()
                    .map(|inside| inside.to_string_lossy().replace('\\', "/"))
            })
            .unwrap_or_default();
        Self {
            top,
            info,
            macros,
            folders,
            prefix,
        }
    }

    fn lines_in(&mut self, folder: &str) -> Vec<Line> {
        if let Some(lines) = self.folders.get(folder) {
            return lines.clone();
        }
        let name = if folder.is_empty() {
            ".gitattributes".to_string()
        } else {
            format!("{folder}/.gitattributes")
        };
        let lines = self
            .top
            .as_ref()
            .and_then(|top| top.read(&name, 1024 * 1024))
            .map(|text| parse(&String::from_utf8_lossy(&text), &mut self.macros))
            .unwrap_or_default();
        self.folders.insert(folder.to_string(), lines.clone());
        lines
    }

    /// The filter driver `name` (relative to the granted folder) goes
    /// through, if any.
    pub fn filter_of(&mut self, name: &str) -> Option<String> {
        let path = if self.prefix.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", self.prefix)
        };
        let mut state = Filter::Unspecified;
        let parts: Vec<&str> = path.split('/').collect();
        let mut folder = String::new();
        for depth in 0..parts.len() {
            if depth > 0 {
                if !folder.is_empty() {
                    folder.push('/');
                }
                folder.push_str(parts[depth - 1]);
            }
            for line in self.lines_in(&folder.clone()) {
                if matches(&line.pattern, &folder, &path) {
                    state = line.filter.clone();
                }
            }
        }
        for line in &self.info {
            if matches(&line.pattern, "", &path) {
                state = line.filter.clone();
            }
        }
        match state {
            Filter::Set(driver) if !driver.is_empty() => Some(driver),
            _ => None,
        }
    }

    /// The names among `names` that go through a filter driver.
    pub fn filtered<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
        names
            .into_iter()
            .filter(|name| self.filter_of(name).is_some())
            .map(str::to_string)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match_as_in_git() {
        assert!(matches("*.psd", "", "art/cover.psd"));
        assert!(matches("*.psd", "art", "art/cover.psd"));
        assert!(!matches("*.psd", "other", "art/cover.psd"));
        assert!(matches("/big.bin", "", "big.bin"));
        assert!(!matches("/big.bin", "", "sub/big.bin"));
        assert!(matches("assets/**", "", "assets/a/b/c.png"));
        assert!(matches("**/models/*.onnx", "", "x/y/models/m.onnx"));
        assert!(matches("**/models/*.onnx", "", "models/m.onnx"));
        assert!(!matches("models/*.onnx", "", "x/models/m.onnx"));
        assert!(matches("data/*.[ch]sv", "", "data/a.csv"));
        assert!(!matches("data/*.[!c]sv", "", "data/a.csv"));
        assert!(matches("f?le", "", "a/file"));
        assert!(!matches("a*b", "", "a/b"));
    }

    #[test]
    fn the_last_line_and_the_deepest_file_win() {
        let mut macros = BTreeMap::new();
        let lines = parse(
            "[attr]lfsfile filter=lfs diff=lfs merge=lfs -text\n*.bin lfsfile\nkeep.bin -filter\n# a comment\n*.txt text\n",
            &mut macros,
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].filter, Filter::Set("lfs".to_string()));
        assert_eq!(lines[1].filter, Filter::Unset);
    }
}
