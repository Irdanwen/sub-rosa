//! The Rust reader against `markdownToDoc`, on the corpus the TypeScript
//! suite (`src/test/note-document-conformance.test.ts`) writes.

use serde_json::{json, Map, Value};

use super::read;
use crate::note_document::{Block, CellAlign, Inline, ListItem, Marks};

const FIXTURE: &str = include_str!("../../../tests/fixtures/note-markdown-v1.json");

fn marks_json(marks: &Marks) -> Vec<Value> {
    let mut out = Vec::new();
    if marks.bold {
        out.push(json!({ "type": "bold" }));
    }
    if marks.italic {
        out.push(json!({ "type": "italic" }));
    }
    if marks.strike {
        out.push(json!({ "type": "strike" }));
    }
    if marks.code {
        out.push(json!({ "type": "code" }));
    }
    if marks.highlight {
        out.push(json!({ "type": "highlight" }));
    }
    if let Some(href) = &marks.link {
        out.push(json!({ "type": "link", "attrs": { "href": href } }));
    }
    out
}

fn inline_json(content: &[Inline]) -> Vec<Value> {
    content
        .iter()
        .map(|inline| match inline {
            Inline::Break => json!({ "type": "hardBreak" }),
            Inline::Text(text, marks) => {
                let marks = marks_json(marks);
                if marks.is_empty() {
                    json!({ "type": "text", "text": text })
                } else {
                    json!({ "type": "text", "text": text, "marks": marks })
                }
            }
        })
        .collect()
}

fn node(kind: &str, attrs: Option<Value>, content: Vec<Value>) -> Value {
    let mut map = Map::new();
    map.insert("type".into(), json!(kind));
    if let Some(attrs) = attrs {
        map.insert("attrs".into(), attrs);
    }
    map.insert("content".into(), Value::Array(content));
    Value::Object(map)
}

fn items_json(items: &[ListItem]) -> Vec<Value> {
    items
        .iter()
        .map(|item| match item.checked {
            Some(checked) => node(
                "taskItem",
                Some(json!({ "checked": checked })),
                blocks_json(&item.blocks),
            ),
            None => node("listItem", None, blocks_json(&item.blocks)),
        })
        .collect()
}

fn block_json(block: &Block) -> Value {
    match block {
        Block::Paragraph(content) => node("paragraph", None, inline_json(content)),
        Block::Heading(level, content) => node(
            "heading",
            Some(json!({ "level": level })),
            inline_json(content),
        ),
        Block::Code { language, text } => node(
            "codeBlock",
            Some(json!({ "language": language })),
            vec![json!({ "type": "text", "text": text })],
        ),
        Block::Rule => node("horizontalRule", None, Vec::new()),
        Block::Quote(children) => node("blockquote", None, blocks_json(children)),
        Block::BulletList(items) => node("bulletList", None, items_json(items)),
        Block::OrderedList { start, items } => node(
            "orderedList",
            Some(json!({ "start": start })),
            items_json(items),
        ),
        Block::TaskList(items) => node("taskList", None, items_json(items)),
        Block::Table(rows) => node(
            "table",
            None,
            rows.iter()
                .enumerate()
                .map(|(index, row)| {
                    let kind = if index == 0 {
                        "tableHeader"
                    } else {
                        "tableCell"
                    };
                    node(
                        "tableRow",
                        None,
                        row.iter()
                            .map(|cell| {
                                let align = match cell.align {
                                    CellAlign::Default => None,
                                    CellAlign::Left => Some(json!({ "align": "left" })),
                                    CellAlign::Center => Some(json!({ "align": "center" })),
                                    CellAlign::Right => Some(json!({ "align": "right" })),
                                };
                                node(
                                    kind,
                                    align,
                                    vec![node("paragraph", None, inline_json(&cell.content))],
                                )
                            })
                            .collect(),
                    )
                })
                .collect(),
        ),
        Block::Image {
            asset,
            job,
            alt,
            width,
        } => node(
            "noteImage",
            Some(json!({ "asset": asset, "job": job, "alt": alt, "width": width })),
            Vec::new(),
        ),
        Block::Callout(kind, children) => node(
            "callout",
            Some(json!({ "kind": kind.name() })),
            blocks_json(children),
        ),
        Block::Details(summary, children) => {
            let mut content = vec![node(
                "detailsSummary",
                None,
                vec![json!({ "type": "text", "text": summary })],
            )];
            content.extend(blocks_json(children));
            node("details", None, content)
        }
        Block::Columns(columns) => node(
            "columns",
            None,
            columns
                .iter()
                .map(|column| node("column", None, blocks_json(column)))
                .collect(),
        ),
        Block::PageBreak => node("pageBreak", None, Vec::new()),
        Block::Toc => node("tableOfContents", None, Vec::new()),
        Block::LinkCard(href) => node("linkCard", Some(json!({ "href": href })), Vec::new()),
    }
}

fn blocks_json(blocks: &[Block]) -> Vec<Value> {
    blocks.iter().map(block_json).collect()
}

/// One spelling for what both sides may write two ways: an empty `content`
/// is absent, an empty text node is nothing, marks are a set sorted by
/// type, and neighbouring text with the same marks is one run.
fn normalize(value: &Value) -> Value {
    let Value::Object(map) = value else {
        return value.clone();
    };
    let mut out = Map::new();
    for (key, field) in map {
        match key.as_str() {
            "content" => {
                let mut children: Vec<Value> = Vec::new();
                for child in field.as_array().into_iter().flatten() {
                    let child = normalize(child);
                    if child["type"] == "text" && child["text"] == "" {
                        continue;
                    }
                    if let (Some(last), true) = (children.last_mut(), child["type"] == "text") {
                        if last["type"] == "text" && last.get("marks") == child.get("marks") {
                            let joined = format!(
                                "{}{}",
                                last["text"].as_str().unwrap_or(""),
                                child["text"].as_str().unwrap_or("")
                            );
                            last["text"] = json!(joined);
                            continue;
                        }
                    }
                    children.push(child);
                }
                if !children.is_empty() {
                    out.insert(key.clone(), Value::Array(children));
                }
            }
            "marks" => {
                let mut marks: Vec<Value> = Vec::new();
                for mark in field.as_array().into_iter().flatten() {
                    // The innermost wins, as it does on the Rust side.
                    marks.retain(|kept| kept["type"] != mark["type"]);
                    marks.push(mark.clone());
                }
                marks.sort_by(|a, b| a["type"].as_str().cmp(&b["type"].as_str()));
                if !marks.is_empty() {
                    out.insert(key.clone(), Value::Array(marks));
                }
            }
            _ => {
                out.insert(key.clone(), field.clone());
            }
        }
    }
    Value::Object(out)
}

#[test]
fn the_reader_builds_the_tree_the_editor_builds() {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture is JSON");
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(cases.len() >= 300, "the corpus is all there");
    let mut failures = Vec::new();
    for case in cases {
        let markdown = case["markdown"].as_str().expect("markdown");
        let ours = normalize(&json!({ "type": "doc", "content": blocks_json(&read(markdown)) }));
        let theirs = normalize(&case["doc"]);
        if ours != theirs {
            failures.push(format!("{markdown:?}\n  rust: {ours}\n  ts:   {theirs}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} notes read differently:\n{}",
        failures.len(),
        cases.len(),
        failures
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn an_empty_note_is_one_empty_paragraph() {
    assert_eq!(read(""), vec![Block::Paragraph(Vec::new())]);
    assert_eq!(read(" \n\n "), vec![Block::Paragraph(Vec::new())]);
}
