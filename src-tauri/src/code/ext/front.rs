//! The front matter of a command or an agent file (lot C3.3), read in the
//! simple form those files use: `key: value`, a flow list `[a, b]`, a block
//! list of values (`- a`) or of small maps (`- key: x` and its indented
//! `key: y` lines). Anything else (a block scalar `|`, a nested list in a
//! map, an indentation it does not expect, a key twice) is not read: the
//! file is refused, never half read.

use std::collections::BTreeMap;

/// A value of the front matter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    List(Vec<Value>),
    Map(BTreeMap<String, Value>),
}

impl Value {
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// What the reader does not read: the file is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unread;

/// The front matter's keys and values; `Err` for what it does not read.
pub type Front = BTreeMap<String, Value>;

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn unquote(text: &str) -> Result<String, Unread> {
    let text = text.trim();
    if let Some(inner) = text.strip_prefix('"') {
        let inner = inner.strip_suffix('"').ok_or(Unread)?;
        return Ok(inner.replace("\\\"", "\"").replace("\\\\", "\\"));
    }
    if let Some(inner) = text.strip_prefix('\'') {
        let inner = inner.strip_suffix('\'').ok_or(Unread)?;
        return Ok(inner.replace("''", "'"));
    }
    if matches!(
        text.chars().next(),
        Some('|' | '>' | '&' | '*' | '!' | '{' | '%' | '@' | '`')
    ) {
        return Err(Unread);
    }
    // A comment after a plain value.
    let text = text.split(" #").next().unwrap_or(text).trim_end();
    Ok(text.to_string())
}

/// A value written on its key's line: a flow list, or a scalar.
fn inline(text: &str) -> Result<Value, Unread> {
    let text = text.trim();
    if let Some(inner) = text.strip_prefix('[') {
        let inner = inner.strip_suffix(']').ok_or(Unread)?;
        if inner.contains(['[', ']', '{', '}']) {
            return Err(Unread);
        }
        let items = inner
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(|item| unquote(item).map(Value::Text))
            .collect::<Result<Vec<_>, Unread>>()?;
        return Ok(Value::List(items));
    }
    unquote(text).map(Value::Text)
}

/// `key: value` split, the key checked.
fn pair(text: &str) -> Result<(String, &str), Unread> {
    let (key, rest) = text.split_once(':').ok_or(Unread)?;
    let key = key.trim();
    if !valid_key(key) {
        return Err(Unread);
    }
    if !rest.is_empty() && !rest.starts_with(' ') {
        return Err(Unread);
    }
    Ok((key.to_string(), rest.trim()))
}

fn insert(map: &mut BTreeMap<String, Value>, key: String, value: Value) -> Result<(), Unread> {
    if map.insert(key, value).is_some() {
        return Err(Unread);
    }
    Ok(())
}

/// Reads `text`, the lines between the `---`.
pub fn parse(text: &str) -> Result<Front, Unread> {
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let skip = |line: &str| line.trim().is_empty() || line.trim_start().starts_with('#');
    let mut front = Front::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        if skip(line) {
            continue;
        }
        if line.starts_with([' ', '\t']) {
            return Err(Unread);
        }
        let (key, rest) = pair(line)?;
        if !rest.is_empty() {
            insert(&mut front, key, inline(rest)?)?;
            continue;
        }
        // A block list under the key.
        let mut items: Vec<Value> = Vec::new();
        let mut dash_indent: Option<usize> = None;
        while index < lines.len() {
            let line = lines[index];
            if skip(line) {
                index += 1;
                continue;
            }
            let trimmed = line.trim_start();
            let indent = line.len() - trimmed.len();
            if line.contains('\t') {
                return Err(Unread);
            }
            if let Some(item) = trimmed
                .strip_prefix('-')
                .filter(|item| item.is_empty() || item.starts_with(' '))
            {
                if dash_indent.is_some_and(|seen| seen != indent) {
                    return Err(Unread);
                }
                dash_indent = Some(indent);
                let item = item.trim();
                match pair(item) {
                    Ok((inner_key, value)) if !item.starts_with(['"', '\'']) => {
                        if value.is_empty() {
                            return Err(Unread);
                        }
                        let mut map = BTreeMap::new();
                        insert(&mut map, inner_key, inline(value)?)?;
                        items.push(Value::Map(map));
                    }
                    _ => items.push(Value::Text(unquote(item)?)),
                }
                index += 1;
                continue;
            }
            if indent == 0 {
                break;
            }
            // A further key of the map item above, indented past its dash.
            let (Some(dash), Some(Value::Map(map))) = (dash_indent, items.last_mut()) else {
                return Err(Unread);
            };
            if indent <= dash {
                return Err(Unread);
            }
            let (inner_key, value) = pair(trimmed)?;
            if value.is_empty() {
                return Err(Unread);
            }
            insert(map, inner_key, inline(value)?)?;
            index += 1;
        }
        insert(&mut front, key, Value::List(items))?;
    }
    Ok(front)
}

#[cfg(test)]
mod tests {
    use super::{parse, Value};

    #[test]
    fn the_simple_form_is_read() {
        let front = parse(
            "description: Review a change # why\nmodel: \"fast\"\ntools: [Read, 'Grep']\nsubtask: true\nparameters:\n  - key: count\n    input_type: number\n  - key: mode\n    options: [a, b]\nlist:\n- one\n- \"two\"\n",
        )
        .unwrap();
        assert_eq!(front["description"], Value::Text("Review a change".into()));
        assert_eq!(front["model"], Value::Text("fast".into()));
        assert_eq!(
            front["tools"],
            Value::List(vec![Value::Text("Read".into()), Value::Text("Grep".into())])
        );
        let Value::List(params) = &front["parameters"] else {
            panic!()
        };
        assert_eq!(params.len(), 2);
        let Value::Map(second) = &params[1] else {
            panic!()
        };
        assert_eq!(second["key"], Value::Text("mode".into()));
        assert_eq!(
            front["list"],
            Value::List(vec![Value::Text("one".into()), Value::Text("two".into())])
        );
    }

    #[test]
    fn what_it_does_not_read_is_refused() {
        for text in [
            "description: |\n  long\n",
            " indented: x\n",
            "a: 1\na: 2\n",
            "key:value\n",
            "list:\n  - a\n    - b\n",
            "params:\n  - key: x\n    options:\n      - a\n",
            "anchor: &x 1\n",
            "map: {a: 1}\n",
            "tools: [a, [b]]\n",
            "bad key: x\n",
            "list:\n  - a\n   stray: x\n",
        ] {
            assert!(parse(text).is_err(), "{text:?}");
        }
    }
}
