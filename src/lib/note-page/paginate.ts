/**
 * Items onto pages: a rule-for-rule port of the PDF writer's paginator
 * (`src-tauri/src/note_document/pdf/paginate.rs`, ADR-0176), so the page view
 * breaks where the file will.
 *
 * An item is placed whole. One that would cross the foot of the page opens
 * the next, and so does one that must stay with what follows (a heading, the
 * first line of a paragraph, a picture and its caption) when what follows
 * would not fit. A gap at the top of a page is dropped, a page break opens a
 * page unless one was just opened.
 *
 * Not ported: the PDF repeats a table's header row on the page a row opens;
 * the page view cannot draw a second copy of a row inside the editor.
 */

export type PageItemKind = "content" | "gap" | "break";

export type PageItem = {
  height: number;
  kind: PageItemKind;
  keepWithNext: boolean;
};

export type Pagination = {
  /** How many pages. */
  pages: number;
  /** For each item, the page (from 0) it landed on; -1 for a dropped gap or a break. */
  pageOf: number[];
  /** For each item, how far down its page's text block it landed. */
  top: number[];
  /** The content items that open a page, in order (the first page excluded). */
  opens: number[];
  /** How far down the last page the last item reaches. */
  end: number;
};

/** The height an item needs on its page: its own, plus everything it keeps
 * with, up to and including the first item that keeps with nothing. A chain
 * taller than a page asks only for the item itself. */
function chainHeight(items: PageItem[], from: number, page: number): number {
  const own = items[from].height;
  if (!items[from].keepWithNext) return own;
  let total = own;
  for (const item of items.slice(from + 1)) {
    if (item.kind === "break") break;
    total += item.height;
    if (item.kind === "content" && !item.keepWithNext) break;
  }
  return total > page ? own : total;
}

export function paginate(items: PageItem[], height: number): Pagination {
  let page = 0;
  let y = 0;
  const pageOf: number[] = [];
  const top: number[] = [];
  const opens: number[] = [];
  // A page opened by a break and left empty so far: the next content opens it.
  let pendingOpen = false;
  let used = false;
  for (let index = 0; index < items.length; index += 1) {
    const item = items[index];
    if (item.kind === "gap") {
      if (y > 0 && y + item.height <= height) {
        pageOf.push(page);
        top.push(y);
        y += item.height;
      } else {
        pageOf.push(-1);
        top.push(y);
      }
      continue;
    }
    if (item.kind === "break") {
      pageOf.push(-1);
      top.push(y);
      if (y > 0) {
        page += 1;
        y = 0;
        pendingOpen = true;
      }
      continue;
    }
    const needed = chainHeight(items, index, height);
    if (y > 0 && y + needed > height) {
      page += 1;
      y = 0;
      pendingOpen = true;
    }
    if (pendingOpen) {
      opens.push(index);
      pendingOpen = false;
    }
    pageOf.push(page);
    top.push(y);
    y += item.height;
    used = true;
  }
  // A last page left with nothing on it (a trailing page break) goes.
  if (pendingOpen && page > 0) {
    page -= 1;
    y = used ? lastEnd(items, pageOf, top, page) : 0;
  }
  return { pages: page + 1, pageOf, top, opens, end: y };
}

function lastEnd(items: PageItem[], pageOf: number[], top: number[], page: number): number {
  for (let index = items.length - 1; index >= 0; index -= 1) {
    if (pageOf[index] === page) return top[index] + items[index].height;
  }
  return 0;
}
