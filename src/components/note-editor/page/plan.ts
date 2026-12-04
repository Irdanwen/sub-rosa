/**
 * From measured items to what the sheet draws: the pages, where each one
 * after the first begins, how tall the break before it must be to carry it to
 * the top of its text block, and how much paper the last page still needs.
 * Pure, so it is tested without a layout engine.
 */
import { PAGE, type Paper, paperPoints, textBox } from "../../../lib/note-page/geometry";
import { paginate } from "../../../lib/note-page/paginate";
import type { MeasuredItem } from "./measure";
import type { HeadingPage, PageBreakSpec } from "./pageBreaks";

export type PagePlan = {
  pages: number;
  breaks: PageBreakSpec[];
  /** Points from the end of the note to the foot of the last sheet. */
  tail: number;
  /** The page each heading begins on, for a contents list's numbers. */
  headings: HeadingPage[];
};

export function planPages(
  items: MeasuredItem[],
  { paper, header, end }: { paper: Paper; header: string; end: number },
): PagePlan {
  const sheet = paperPoints(paper).height;
  const text = textBox(paper).height;
  const result = paginate(items, text);
  const breaks: PageBreakSpec[] = [];
  // Every break shifts what follows it by its own height.
  let drawn = 0;
  result.opens.forEach((index, order) => {
    const at = items[index].at;
    if (!at) return;
    const page = order + 1;
    // The sheet's top of page `page`, its margin, minus where the content
    // after the break would sit with the breaks above already drawn.
    const target = page * (sheet + PAGE.viewGap);
    const height = Math.max(0, target - (at.top + drawn));
    drawn += height;
    breaks.push({
      pos: at.pos,
      context: at.context,
      inset: at.inset,
      span: at.span,
      entry: at.entry,
      height,
      page,
      pages: result.pages,
      header,
    });
  });
  // The last sheet runs to its foot: the room its text block has left, then
  // its bottom margin.
  const last = result.pages * (sheet + PAGE.viewGap) - PAGE.viewGap;
  const tail = Math.max(PAGE.margin.bottom, last - PAGE.margin.top - (end + drawn));
  const headings: HeadingPage[] = [];
  items.forEach((item, index) => {
    if (!item.headings || result.pageOf[index] < 0) return;
    for (const pos of item.headings) headings.push({ pos, page: result.pageOf[index] + 1 });
  });
  return { pages: result.pages, breaks, tail, headings };
}

/** Whether two lists of heading pages say the same thing. */
export function sameHeadings(a: HeadingPage[], b: HeadingPage[]) {
  return (
    a.length === b.length &&
    a.every((heading, index) => heading.pos === b[index].pos && heading.page === b[index].page)
  );
}

/** Whether two plans draw the same thing, to a quarter of a point. */
export function sameBreaks(a: PageBreakSpec[], b: PageBreakSpec[]) {
  if (a.length !== b.length) return false;
  return a.every((spec, index) => {
    const other = b[index];
    return (
      spec.pos === other.pos &&
      spec.context === other.context &&
      spec.page === other.page &&
      spec.pages === other.pages &&
      spec.header === other.header &&
      (spec.span ?? 0) === (other.span ?? 0) &&
      spec.entry === other.entry &&
      Math.abs(spec.height - other.height) < 0.25 &&
      Math.abs(spec.inset - other.inset) < 0.5
    );
  });
}
