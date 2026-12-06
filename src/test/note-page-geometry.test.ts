// @ts-expect-error node:fs is available in the Vitest runtime.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { PAGE } from "../lib/note-page/geometry";

/**
 * The page view and the PDF writer print the same page (ADR-0176, ADR-0178):
 * one set of numbers, `src/lib/note-page/geometry.json`, which the page view
 * imports and the writer compiles in (`note_document/geometry.rs`). This test
 * holds the writer to reading it: no copy of a page number may come back as
 * a constant of its own.
 */
// Vitest runs from the repository's root.
const writer = "src-tauri/src/note_document";

describe("the page view and the PDF writer share one page", () => {
  it("compiles the page view's file into the writer", () => {
    const geometry = readFileSync(`${writer}/geometry.rs`, "utf8");
    expect(geometry).toContain('include_str!("../../../src/lib/note-page/geometry.json")');
    const pdf = readFileSync(`${writer}/pdf/mod.rs`, "utf8");
    const layout = readFileSync(`${writer}/pdf/layout.rs`, "utf8");
    const document = readFileSync(`${writer}/mod.rs`, "utf8");
    for (const source of [pdf, layout]) {
      expect(source).toContain("PAGE.");
      expect(source).not.toMatch(
        /const (MARGIN_X|MARGIN_TOP|MARGIN_BOTTOM|BODY|LEADING|TABLE_TEXT|CELL_PAD|LIST_INDENT): f32/,
      );
    }
    expect(document).toContain("geometry::PAGE.papers.a4");
    expect(document).not.toMatch(/Paper::A4 => \([0-9]+\.[0-9]+, /);
  });

  it("keeps the folio where the writer puts it, half the bottom margin up", () => {
    expect(PAGE.footer.baselineFromBottom).toBe(PAGE.margin.bottom / 2);
  });
});
