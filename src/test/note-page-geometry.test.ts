// @ts-expect-error node:fs is available in the Vitest runtime.
import { existsSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { PAGE } from "../lib/note-page/geometry";

/**
 * The page view and the PDF writer print the same page (ADR-0176): one set of
 * numbers, `src/lib/note-page/geometry.json`. The writer lives on another
 * branch until the two merge; from the moment it is in the tree, this test
 * reads its constants and fails on any that disagree, until the writer reads
 * the JSON itself (FORK_NOTES, "Page view": what the merge must unite).
 */
// Vitest runs from the repository's root.
const writer = "src-tauri/src/note_document";

function constant(source: string, name: string): number {
  const match = new RegExp(`const ${name}: f32 = ([0-9.]+);`).exec(source);
  if (!match)
    throw new Error(
      `${name} is no longer a constant of the PDF writer: unite it with geometry.json`,
    );
  return Number(match[1]);
}

describe("the page view and the PDF writer share one page", () => {
  it.runIf(existsSync(writer))("prints with the page view's numbers", () => {
    const pdf = readFileSync(`${writer}/pdf/mod.rs`, "utf8");
    const layout = readFileSync(`${writer}/pdf/layout.rs`, "utf8");
    const document = readFileSync(`${writer}/mod.rs`, "utf8");
    expect(constant(pdf, "MARGIN_X")).toBe(PAGE.margin.x);
    expect(constant(pdf, "MARGIN_TOP")).toBe(PAGE.margin.top);
    expect(constant(pdf, "MARGIN_BOTTOM")).toBe(PAGE.margin.bottom);
    expect(constant(layout, "BODY")).toBe(PAGE.body.size);
    expect(constant(layout, "LEADING")).toBe(PAGE.body.leading);
    expect(constant(layout, "TABLE_TEXT")).toBe(PAGE.table.size);
    expect(constant(layout, "CELL_PAD")).toBe(PAGE.table.cellPad);
    expect(constant(layout, "LIST_INDENT")).toBe(PAGE.list.indent);
    const a4 = /Paper::A4 => \(([0-9.]+), ([0-9.]+)\)/.exec(document);
    const letter = /Paper::Letter => \(([0-9.]+), ([0-9.]+)\)/.exec(document);
    expect(a4?.slice(1).map(Number)).toEqual(PAGE.papers.a4);
    expect(letter?.slice(1).map(Number)).toEqual(PAGE.papers.letter);
    const headings =
      /let size = match level \{\s*1 => ([0-9.]+),\s*2 => ([0-9.]+),\s*_ => ([0-9.]+),/.exec(
        layout,
      );
    expect(headings?.slice(1).map(Number)).toEqual(PAGE.headings.sizes);
    expect(pdf).toContain(`/F1 ${PAGE.header.size.toFixed(0)} Tf`);
    expect(PAGE.footer.baselineFromBottom).toBe(PAGE.margin.bottom / 2);
  });

  it("says what the merge must unite while the writer is elsewhere", () => {
    const notes = readFileSync("FORK_NOTES.md", "utf8");
    expect(notes).toContain("geometry.json");
    expect(notes).toContain("note-page-geometry.test.ts");
  });

  it("keeps the folio where the writer puts it, half the bottom margin up", () => {
    expect(PAGE.footer.baselineFromBottom).toBe(PAGE.margin.bottom / 2);
  });
});
