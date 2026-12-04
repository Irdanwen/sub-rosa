//! Items onto pages.
//!
//! An item is placed whole. One that would cross the foot of the page opens
//! the next, and so does one that must stay with what follows (a heading,
//! the first line of a paragraph, a picture and its caption) when what
//! follows would not fit. A gap at the top of a page is dropped, a page
//! break opens a page unless one was just opened, and a table row that opens
//! a page brings its table's header row with it.

use std::collections::HashMap;

use super::layout::{Item, Kind};

#[derive(Debug, Default)]
pub struct Page {
    /// Items and where they landed, down from the top of the text block.
    pub items: Vec<(Item, f32)>,
}

/// Pages, and for each heading the page (from 0) and height it landed at.
pub fn paginate(items: Vec<Item>, height: f32) -> (Vec<Page>, HashMap<usize, (usize, f32)>) {
    let mut pages = vec![Page::default()];
    let mut anchors = HashMap::new();
    let mut y = 0.0f32;
    for index in 0..items.len() {
        let item = &items[index];
        match item.kind {
            Kind::Gap => {
                if y > 0.0 && y + item.height <= height {
                    y += item.height;
                }
                continue;
            }
            Kind::PageBreak => {
                if y > 0.0 {
                    pages.push(Page::default());
                    y = 0.0;
                }
                continue;
            }
            Kind::Content => {}
        }
        let needed = chain_height(&items, index, height);
        if y > 0.0 && y + needed > height {
            pages.push(Page::default());
            y = 0.0;
            if let Some(header) = &item.header {
                let page = pages.last_mut().expect("a page");
                page.items.push(((**header).clone(), y));
                y += header.height;
            }
        }
        let page_number = pages.len() - 1;
        for (anchor, offset) in &item.anchors {
            anchors.entry(*anchor).or_insert((page_number, y + offset));
        }
        pages
            .last_mut()
            .expect("a page")
            .items
            .push((item.clone(), y));
        y += item.height;
    }
    // A last page left with nothing on it (a trailing page break) goes.
    while pages.len() > 1 && pages.last().is_some_and(|page| page.items.is_empty()) {
        pages.pop();
    }
    (pages, anchors)
}

/// The height an item needs on its page: its own, plus everything it keeps
/// with, up to and including the first item that keeps with nothing. A
/// chain taller than a page asks only for the item itself.
fn chain_height(items: &[Item], from: usize, page: f32) -> f32 {
    let own = items[from].height;
    if !items[from].keep_with_next {
        return own;
    }
    let mut total = own;
    for item in &items[from + 1..] {
        match item.kind {
            Kind::PageBreak => break,
            Kind::Gap => total += item.height,
            Kind::Content => {
                total += item.height;
                if !item.keep_with_next {
                    break;
                }
            }
        }
    }
    if total > page {
        own
    } else {
        total
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::{Item, Kind};
    use super::*;

    fn item(height: f32, keep: bool) -> Item {
        Item {
            height,
            draws: Vec::new(),
            kind: Kind::Content,
            keep_with_next: keep,
            decor: Vec::new(),
            anchors: Vec::new(),
            header: None,
        }
    }

    #[test]
    fn items_fill_a_page_then_open_the_next() {
        let items = vec![item(40.0, false); 5];
        let (pages, _) = paginate(items, 100.0);
        assert_eq!(pages.len(), 3);
        assert_eq!(pages[0].items.len(), 2);
    }

    #[test]
    fn a_heading_never_sits_alone_at_the_foot_of_a_page() {
        let mut items = vec![item(70.0, false)];
        let mut heading = item(20.0, true);
        heading.anchors.push((0, 0.0));
        items.push(heading);
        items.push(item(20.0, false));
        let (pages, anchors) = paginate(items, 100.0);
        assert_eq!(pages.len(), 2);
        assert_eq!(anchors[&0], (1, 0.0));
    }

    #[test]
    fn gaps_vanish_at_the_top_and_breaks_open_pages_once() {
        let mut gap = item(10.0, false);
        gap.kind = Kind::Gap;
        let mut page_break = item(0.0, false);
        page_break.kind = Kind::PageBreak;
        let items = vec![
            gap.clone(),
            item(10.0, false),
            page_break.clone(),
            page_break.clone(),
            gap,
            item(10.0, false),
            page_break,
        ];
        let (pages, _) = paginate(items, 100.0);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].items[0].1, 0.0);
        assert_eq!(pages[1].items[0].1, 0.0);
    }

    #[test]
    fn a_table_row_that_opens_a_page_brings_the_header() {
        let header = item(15.0, true);
        let mut row = item(30.0, false);
        row.header = Some(Box::new(header.clone()));
        let items = vec![header, row.clone(), row.clone(), row.clone(), row];
        let (pages, _) = paginate(items, 100.0);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[1].items.len(), 3);
        assert_eq!(pages[1].items[0].0.height, 15.0);
    }
}
