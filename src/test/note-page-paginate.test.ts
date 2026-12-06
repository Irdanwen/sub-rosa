import { describe, expect, it } from "vitest";
import { type PageItem, paginate } from "../lib/note-page/paginate";
import type { MeasuredItem } from "../components/note-editor/page/measure";
import { planPages, sameBreaks } from "../components/note-editor/page/plan";
import { PAGE, paperPoints, textBox } from "../lib/note-page/geometry";

const item = (height: number, keepWithNext = false): PageItem => ({
  height,
  kind: "content",
  keepWithNext,
});
const gap = (height: number): PageItem => ({ height, kind: "gap", keepWithNext: false });
const pageBreak: PageItem = { height: 0, kind: "break", keepWithNext: false };

// The first three cases are the PDF writer's own tests
// (src-tauri/src/note_document/pdf/paginate.rs), so the two paginators answer
// the same questions the same way.
describe("the page view breaks where the PDF does", () => {
  it("fills a page, then opens the next", () => {
    const result = paginate(Array(5).fill(item(40)), 100);
    expect(result.pages).toBe(3);
    expect(result.pageOf).toEqual([0, 0, 1, 1, 2]);
    expect(result.opens).toEqual([2, 4]);
  });

  it("never leaves a heading alone at the foot of a page", () => {
    const result = paginate([item(70), item(20, true), item(20)], 100);
    expect(result.pages).toBe(2);
    expect(result.pageOf).toEqual([0, 1, 1]);
    expect(result.top[1]).toBe(0);
  });

  it("drops gaps at the top of a page and opens a page once per break", () => {
    const result = paginate(
      [gap(10), item(10), pageBreak, pageBreak, gap(10), item(10), pageBreak],
      100,
    );
    expect(result.pages).toBe(2);
    expect(result.top[1]).toBe(0);
    expect(result.top[5]).toBe(0);
    expect(result.opens).toEqual([5]);
  });

  it("asks only for the item itself when what it keeps with is taller than a page", () => {
    const chain = [item(30, true), item(40, true), item(40, true), item(40)];
    const result = paginate([item(60), ...chain], 100);
    // The chain (150) cannot fit any page: the first link goes where it fits.
    expect(result.pageOf[1]).toBe(0);
  });

  it("keeps a gap that fits and drops one that would cross the foot", () => {
    const fits = paginate([item(50), gap(20), item(20)], 100);
    expect(fits.top[2]).toBe(70);
    const crosses = paginate([item(90), gap(20), item(20)], 100);
    expect(crosses.pageOf[1]).toBe(-1);
    expect(crosses.pageOf[2]).toBe(1);
    expect(crosses.top[2]).toBe(0);
  });

  it("ends on the last page that holds something", () => {
    const result = paginate([item(30), pageBreak], 100);
    expect(result.pages).toBe(1);
    expect(result.end).toBe(30);
  });
});

const measured = (height: number, flowTop: number, pos: number, keep = false): MeasuredItem => ({
  height,
  kind: "content",
  keepWithNext: keep,
  flowTop,
  at: { pos, context: "block", inset: PAGE.margin.x, top: flowTop },
});

describe("planning the sheet", () => {
  const text = textBox("a4").height;
  const sheet = paperPoints("a4").height;

  it("carries the first item of a page to the top of its text block", () => {
    const lines = Array.from({ length: 60 }, (_, index) => measured(15, index * 15, 1 + index * 3));
    const plan = planPages(lines, { paper: "a4", header: "Minutes", end: 60 * 15 });
    const perPage = Math.floor(text / 15);
    expect(plan.pages).toBe(Math.ceil(60 / perPage));
    const first = plan.breaks[0];
    expect(first.pos).toBe(1 + perPage * 3);
    // The rest of page one, its bottom margin, the desk, the next top margin.
    expect(first.height).toBeCloseTo(sheet + PAGE.viewGap - perPage * 15, 5);
    expect(first.page).toBe(1);
    expect(first.pages).toBe(plan.pages);
    expect(first.header).toBe("Minutes");
    // Every page after the first starts at its sheet's top plus the margin.
    let drawn = 0;
    plan.breaks.forEach((spec, order) => {
      const opener = lines.find((line) => line.at?.pos === spec.pos);
      expect(PAGE.margin.top + (opener?.flowTop ?? 0) + drawn + spec.height).toBeCloseTo(
        (order + 1) * (sheet + PAGE.viewGap) + PAGE.margin.top,
        5,
      );
      drawn += spec.height;
    });
  });

  it("runs the last sheet down to its foot", () => {
    const plan = planPages([measured(15, 0, 1)], { paper: "letter", header: "", end: 15 });
    expect(plan.pages).toBe(1);
    expect(PAGE.margin.top + 15 + plan.tail).toBeCloseTo(paperPoints("letter").height, 5);
  });

  it("compares plans to a quarter of a point, so a measure that changes nothing draws nothing", () => {
    const plan = planPages(
      Array.from({ length: 80 }, (_, index) => measured(15, index * 15, 1 + index)),
      { paper: "a4", header: "", end: 1200 },
    );
    const nudged = plan.breaks.map((spec) => ({ ...spec, height: spec.height + 0.1 }));
    expect(sameBreaks(plan.breaks, nudged)).toBe(true);
    const moved = plan.breaks.map((spec) => ({ ...spec, height: spec.height + 1 }));
    expect(sameBreaks(plan.breaks, moved)).toBe(false);
  });
});

describe("planning a contents list and its numbers", () => {
  it("breaks between two entries of a list, and gives each heading its page", () => {
    const text = textBox("a4").height;
    const entry = (index: number, flowTop: number): MeasuredItem => ({
      height: 15,
      kind: "content",
      keepWithNext: false,
      flowTop,
      at: { pos: 4, context: "entry", entry: index, inset: PAGE.margin.x, top: flowTop },
    });
    const count = Math.ceil(text / 15) + 3;
    const entries = Array.from({ length: count }, (_, index) => entry(index, index * 15));
    const heading: MeasuredItem = {
      ...measured(20, count * 15, 40, true),
      headings: [40],
    };
    const plan = planPages([...entries, heading, measured(15, count * 15 + 20, 60)], {
      paper: "a4",
      header: "",
      end: count * 15 + 35,
    });
    const first = plan.breaks[0];
    expect(first.context).toBe("entry");
    expect(first.pos).toBe(4);
    expect(first.entry).toBe(Math.floor(text / 15));
    expect(plan.headings).toEqual([{ pos: 40, page: 2 }]);
  });
});
