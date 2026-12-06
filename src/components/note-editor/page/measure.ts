/**
 * The note on its sheet, read back as the PDF writer's items (ADR-0176): a
 * line of text, a table row, a picture, the space between them, a page break.
 * The sheet sets the note in the writer's type (`note-page.css`), so the
 * heights measured here are the heights the writer computes; `paginate`
 * then places them by the writer's rules.
 *
 * Every length is in points, down from the top of the first page's text
 * block, as if no break were drawn: the breaks already on screen are taken
 * out, so measuring never chases its own decorations.
 */
import type { Node as PMNode } from "@tiptap/pm/model";
import type { EditorView } from "@tiptap/pm/view";
import { PAGE } from "../../../lib/note-page/geometry";
import type { PageItem } from "../../../lib/note-page/paginate";
import type { PageBreakSpec } from "./pageBreaks";

export type BreakPlace = Pick<PageBreakSpec, "pos" | "context" | "inset" | "span" | "entry"> & {
  /** Points, breaks taken out: where what follows the break starts now. */
  top: number;
};

export type MeasuredItem = PageItem & {
  /** Points from the top of the first page's text block, breaks taken out. */
  flowTop: number;
  /** Where a break goes if this item opens a page. */
  at?: BreakPlace;
  /** The headings that begin with this item (a heading's first line, or a
   * block measured whole that holds some), by position. */
  headings?: number[];
};

type Ruler = {
  view: EditorView;
  sheet: DOMRect;
  /** CSS pixels per point at the zoom shown. */
  scale: number;
  /** The breaks drawn now: their top and height, in points from the sheet's top. */
  drawn: { top: number; height: number }[];
};

/** Blocks a break may not go inside of when it is their first line: the
 * marker of a list item belongs with its first line. */
const LEADING_WRAPPERS = new Set(["listItem", "taskItem"]);
/** Measured whole, as the writer places them. */
const WHOLE = new Set(["noteImage", "linkCard", "horizontalRule", "columns"]);

function pt(ruler: Ruler, px: number) {
  return px / ruler.scale;
}

/** Points from the sheet's top, for a viewport y. */
function fromSheet(ruler: Ruler, y: number) {
  return pt(ruler, y - ruler.sheet.top);
}

/** Points from the first text block's top, with the breaks drawn above taken out. */
function flow(ruler: Ruler, y: number) {
  const atSheet = fromSheet(ruler, y);
  let above = 0;
  for (const gap of ruler.drawn) if (gap.top < atSheet - 0.25) above += gap.height;
  return atSheet - above - PAGE.margin.top;
}

function insetOf(ruler: Ruler, element: Element | null) {
  if (!element) return PAGE.margin.x;
  return pt(ruler, element.getBoundingClientRect().left - ruler.sheet.left);
}

type LineBox = { center: number; left: number };

/** The lines a block of text is set in: one per row of glyph boxes. */
function textLines(element: HTMLElement): LineBox[] {
  const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  const boxes: { top: number; bottom: number; left: number }[] = [];
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    // A break's own words (the folio, the running header) are not the note's.
    if (!node.textContent || node.parentElement?.closest(".note-page-gap")) continue;
    range.selectNodeContents(node);
    for (const rect of Array.from(range.getClientRects())) {
      if (rect.height <= 0) continue;
      boxes.push({ top: rect.top, bottom: rect.bottom, left: rect.left });
    }
  }
  boxes.sort((a, b) => a.top - b.top || a.left - b.left);
  const lines: { top: number; bottom: number; left: number }[] = [];
  for (const box of boxes) {
    const last = lines.at(-1);
    if (last && box.top < last.bottom - 1) {
      last.top = Math.min(last.top, box.top);
      last.bottom = Math.max(last.bottom, box.bottom);
      last.left = Math.min(last.left, box.left);
    } else {
      lines.push({ ...box });
    }
  }
  return lines.map((line) => ({ center: (line.top + line.bottom) / 2, left: line.left }));
}

function lineHeightPx(element: HTMLElement) {
  const style = getComputedStyle(element);
  const value = Number.parseFloat(style.lineHeight);
  if (Number.isFinite(value)) return value;
  return Number.parseFloat(style.fontSize) * PAGE.body.leading;
}

/** Where a break before a whole block goes: outside the list item it opens. */
function blockPlace(ruler: Ruler, pos: number, top: number): BreakPlace {
  const { doc } = ruler.view.state;
  let at = pos;
  for (;;) {
    const $at = doc.resolve(at);
    if ($at.depth === 0 || !LEADING_WRAPPERS.has($at.parent.type.name) || $at.index() !== 0) break;
    at = $at.before();
  }
  const element = ruler.view.nodeDOM(at);
  return {
    pos: at,
    context: "block",
    inset: insetOf(ruler, element instanceof Element ? element : null),
    top,
  };
}

function keepFor(node: PMNode, index: number, count: number) {
  switch (node.type.name) {
    case "heading":
    case "detailsSummary":
      return true;
    case "codeBlock":
      // A short block stays whole; a long one leaves two lines on each side.
      return count <= PAGE.code.keptWholeUpTo || index === 0 || index + 2 >= count;
    default:
      // One line is never left alone at the foot or the head of a page.
      return count >= 2 && (index === 0 || index === count - 2);
  }
}

function textblock(ruler: Ruler, node: PMNode, pos: number, out: MeasuredItem[]) {
  const element = ruler.view.nodeDOM(pos);
  if (!(element instanceof HTMLElement)) return;
  const rect = element.getBoundingClientRect();
  const style = getComputedStyle(element);
  const contentTop = rect.top + Number.parseFloat(style.paddingTop || "0");
  const height = lineHeightPx(element);
  const code = node.type.name === "codeBlock";
  let lines: LineBox[];
  if (code || !node.textContent) {
    // Code keeps its empty lines, which hold no glyph to measure: its lines
    // are a grid of its line height.
    const inner =
      rect.height -
      Number.parseFloat(style.paddingTop || "0") -
      Number.parseFloat(style.paddingBottom || "0");
    const count = Math.max(1, Math.round(inner / height));
    lines = Array.from({ length: count }, (_, index) => ({
      center: contentTop + height * (index + 0.5),
      left: rect.left + Number.parseFloat(style.paddingLeft || "0"),
    }));
  } else {
    lines = textLines(element);
    if (!lines.length) lines = [{ center: contentTop + height / 2, left: rect.left }];
  }
  const first = flow(ruler, lines[0].center - height / 2);
  const padTop = pt(ruler, Number.parseFloat(style.paddingTop || "0"));
  const padBottom = pt(ruler, Number.parseFloat(style.paddingBottom || "0"));
  if (code && padTop > 0) {
    // The writer's opening pad: kept with the first line, so the ground
    // opens with it.
    const top = flow(ruler, rect.top);
    out.push({
      kind: "content",
      height: padTop,
      keepWithNext: true,
      flowTop: top,
      at: blockPlace(ruler, pos, top),
    });
  }
  lines.forEach((line, index) => {
    const top = flow(ruler, line.center - height / 2);
    const hit =
      index === 0 && !code
        ? null
        : ruler.view.posAtCoords({ left: line.left + 1, top: line.center });
    const at: BreakPlace =
      hit && hit.pos > pos && hit.pos < pos + node.nodeSize - 1
        ? { pos: hit.pos, context: "inline", inset: insetOf(ruler, element), top }
        : // The line's start could not be found: the whole block goes over.
          blockPlace(ruler, pos, first);
    out.push({
      kind: "content",
      height: pt(ruler, height),
      keepWithNext: keepFor(node, index, lines.length),
      flowTop: top,
      at,
      headings: index === 0 && node.type.name === "heading" ? [pos] : undefined,
    });
  });
  if (code && padBottom > 0) {
    const top = flow(ruler, rect.bottom) - padBottom;
    out.push({ kind: "content", height: padBottom, keepWithNext: false, flowTop: top });
  }
}

function table(ruler: Ruler, node: PMNode, pos: number, out: MeasuredItem[]) {
  const span = node.firstChild?.childCount ?? 1;
  const wrapper = ruler.view.nodeDOM(pos);
  const tableElement =
    wrapper instanceof HTMLElement ? (wrapper.querySelector("table") ?? wrapper) : null;
  node.forEach((_row, offset, index) => {
    const rowPos = pos + 1 + offset;
    const element = ruler.view.nodeDOM(rowPos);
    if (!(element instanceof HTMLElement)) return;
    const rect = element.getBoundingClientRect();
    const top = flow(ruler, rect.top);
    out.push({
      kind: "content",
      height: pt(ruler, rect.height),
      // The header row goes with the first row of the body.
      keepWithNext: index === 0 && node.childCount > 1,
      flowTop: top,
      at:
        index === 0
          ? blockPlace(ruler, pos, top)
          : { pos: rowPos, context: "row", inset: insetOf(ruler, tableElement), span, top },
    });
  });
}

/** A contents list as the writer sets it: its title kept with the first
 * entry, then one item per entry, a page free to begin before any of them. */
function contents(ruler: Ruler, pos: number, out: MeasuredItem[]) {
  const element = ruler.view.nodeDOM(pos);
  if (!(element instanceof HTMLElement)) return;
  const titleElement = element.querySelector(".note-toc-title");
  const list = element.querySelector(".note-toc-list");
  if (!titleElement || !list) {
    whole(ruler, pos, out);
    return;
  }
  const box = element.getBoundingClientRect();
  const top = flow(ruler, box.top);
  out.push({
    kind: "content",
    height: pt(ruler, titleElement.getBoundingClientRect().bottom - box.top),
    keepWithNext: true,
    flowTop: top,
    at: blockPlace(ruler, pos, top),
  });
  const inset = insetOf(ruler, list);
  const entries = Array.from(list.children).filter(
    (child) => !child.classList.contains("note-page-gap-entry"),
  );
  entries.forEach((entry, index) => {
    const rect = entry.getBoundingClientRect();
    const entryTop = flow(ruler, rect.top);
    out.push({
      kind: "content",
      height: pt(ruler, rect.height),
      keepWithNext: false,
      flowTop: entryTop,
      at: { pos, context: "entry", entry: index, inset, top: entryTop },
    });
  });
}

function whole(ruler: Ruler, pos: number, out: MeasuredItem[]) {
  const element = ruler.view.nodeDOM(pos);
  if (!(element instanceof HTMLElement)) return;
  const rect = element.getBoundingClientRect();
  const top = flow(ruler, rect.top);
  // Headings inside (a column's) are on the page the block is on.
  const headings: number[] = [];
  ruler.view.state.doc.nodeAt(pos)?.descendants((child, offset) => {
    if (child.type.name === "heading") headings.push(pos + 1 + offset);
    return child.type.name !== "heading";
  });
  out.push({
    kind: "content",
    height: pt(ruler, rect.height),
    keepWithNext: false,
    flowTop: top,
    at: blockPlace(ruler, pos, top),
    headings: headings.length ? headings : undefined,
  });
}

/** A view's own line of type above a container's content (a callout's
 * label), with the container's opening pad above it, as the writer sets them. */
function label(ruler: Ruler, pos: number, selector: string, out: MeasuredItem[]) {
  const element = ruler.view.nodeDOM(pos);
  const labelElement = element instanceof HTMLElement ? element.querySelector(selector) : null;
  if (!(element instanceof HTMLElement) || !(labelElement instanceof HTMLElement)) return;
  const box = element.getBoundingClientRect();
  const rect = labelElement.getBoundingClientRect();
  const top = flow(ruler, box.top);
  out.push({
    kind: "content",
    height: pt(ruler, rect.bottom - box.top),
    keepWithNext: true,
    flowTop: top,
    at: blockPlace(ruler, pos, top),
  });
}

/** The space between two items, which the writer drops at a page's top. */
function withGaps(items: MeasuredItem[]): MeasuredItem[] {
  const out: MeasuredItem[] = [];
  let bottom: number | null = null;
  for (const item of items) {
    if (item.kind === "content" && bottom !== null) {
      const space = item.flowTop - bottom;
      if (space > 0.25) {
        out.push({ kind: "gap", height: space, keepWithNext: false, flowTop: bottom });
      }
    }
    out.push(item);
    if (item.kind === "content") bottom = item.flowTop + item.height;
  }
  return out;
}

function makeRuler(view: EditorView, sheet: HTMLElement, scale: number): Ruler {
  const ruler: Ruler = { view, sheet: sheet.getBoundingClientRect(), scale, drawn: [] };
  for (const gap of Array.from(sheet.querySelectorAll<HTMLElement>(".note-page-gap"))) {
    const rect = gap.getBoundingClientRect();
    ruler.drawn.push({ top: fromSheet(ruler, rect.top), height: pt(ruler, rect.height) });
  }
  return ruler;
}

/** A picture with no width of its own prints at its size at 96 pixels to the
 * inch, three quarters of a point per pixel; at a zoom below 100 % the
 * browser would keep its pixels. Gives each one its size in points. */
export function sizeNaturalImages(sheet: HTMLElement) {
  for (const image of Array.from(
    sheet.querySelectorAll<HTMLImageElement>(".note-image:not([data-width]) img"),
  )) {
    if (!image.naturalWidth) continue;
    const value = String(image.naturalWidth * PAGE.image.pointsPerPixel);
    if (image.style.getPropertyValue("--natural") !== value) {
      image.style.setProperty("--natural", value);
    }
  }
}

export function measurePage({
  view,
  sheet,
  scale,
  title,
}: {
  view: EditorView;
  sheet: HTMLElement;
  scale: number;
  /** The title set at the top of the first page, measured whole. */
  title: HTMLElement | null;
}): { items: MeasuredItem[]; end: number } {
  const ruler = makeRuler(view, sheet, scale);
  const items: MeasuredItem[] = [];
  if (title) {
    const rect = title.getBoundingClientRect();
    items.push({
      kind: "content",
      height: pt(ruler, rect.height),
      keepWithNext: false,
      flowTop: flow(ruler, rect.top),
    });
  }
  view.state.doc.descendants((node, pos) => {
    const name = node.type.name;
    if (name === "pageBreak") {
      items.push({ kind: "break", height: 0, keepWithNext: false, flowTop: 0 });
      return false;
    }
    if (name === "table") {
      table(ruler, node, pos, items);
      return false;
    }
    if (name === "tableOfContents") {
      contents(ruler, pos, items);
      return false;
    }
    if (WHOLE.has(name)) {
      // A picture is measured with its caption, so nothing is left to keep with.
      whole(ruler, pos, items);
      return false;
    }
    if (node.isTextblock) {
      // An empty paragraph is space to the writer, not a line: it never
      // opens a page, and one closing the note adds none.
      if (name !== "paragraph" || node.content.size > 0) textblock(ruler, node, pos, items);
      return false;
    }
    if (name === "callout") label(ruler, pos, ".note-callout-label", items);
    return true;
  });
  // Where the note ends, for the last page's foot.
  const end = flow(ruler, view.dom.getBoundingClientRect().bottom);
  return { items: withGaps(items), end };
}
