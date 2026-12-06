/**
 * The picker's tiles collapsed into overlapping bands (both engines): its grid
 * scrolled on its own inside the dialog's flex column, got shrunk to the
 * height left over, and its auto rows shrank with it, because a tile that
 * clips its overflow has no minimum height. jsdom has no layout, so the
 * geometry was measured in a browser bench; this holds the rules that fixed it.
 */
import { describe, expect, it } from "vitest";
import studioCss from "../styles/studio.css?raw";

function rule(selector: string) {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = new RegExp(`^${escaped}\\s*\\{([^}]*)\\}`, "m").exec(studioCss);
  if (!match) throw new Error(`Missing CSS rule for ${selector}`);
  return match[1];
}

describe("the gallery picker's layout", () => {
  it("sizes each row to its square tiles, never to what is left of a box", () => {
    const grid = rule(".studio-picker-grid");
    expect(grid).toContain("grid-auto-rows: max-content;");
    // A grid that scrolls by itself is a flex item that can be shrunk.
    expect(grid).not.toMatch(/max-height|overflow/);
    expect(rule(".studio-picker-cell")).toContain("aspect-ratio: 1;");
  });

  it("scrolls in one region that is allowed to shrink", () => {
    const scroll = rule(".studio-picker-scroll");
    expect(scroll).toContain("overflow-y: auto;");
    expect(scroll).toContain("min-height: 0;");
    expect(scroll).toContain("flex: 1 1 auto;");
  });

  it("covers the tile with the picture instead of squashing it", () => {
    expect(rule(".studio-picker-cell img")).toContain("object-fit: cover;");
  });
});
