import { render, screen } from "@testing-library/react";
// @ts-expect-error node:fs is available in the Vitest runtime.
import { readFileSync } from "node:fs";
import { useRef } from "react";
import { describe, expect, it } from "vitest";
import { Popover } from "../components/ui/Popover";

/**
 * The Studio's stage is a screening room, dark in both themes. Lent to
 * another surface (a note's picture window, ADR-0177) it wears the app's
 * theme instead, and so do the menus it opens, which are portaled to the
 * body and so cannot inherit it.
 */

function StageMenu({ room }: { room?: string }) {
  const anchor = useRef<HTMLButtonElement>(null);
  return (
    <div className="stage" data-stage-room={room}>
      <button ref={anchor} type="button">
        Model
      </button>
      <Popover anchorRef={anchor} open onClose={() => undefined} label="Models" tone="stage">
        <p>list</p>
      </Popover>
    </div>
  );
}

describe("the stage's room", () => {
  it("gives a stage menu the room of the stage it opens from", () => {
    const { unmount } = render(<StageMenu room="app" />);
    expect(screen.getByRole("dialog", { name: "Models" }).getAttribute("data-stage-room")).toBe(
      "app",
    );
    unmount();
    render(<StageMenu />);
    // In the Studio: no room, so the dark one.
    expect(screen.getByRole("dialog", { name: "Models" }).hasAttribute("data-stage-room")).toBe(
      false,
    );
  });

  it("points the stage's four tokens at the app's surface, and only for a lent stage", () => {
    const css = (readFileSync("src/components/studio/stage/stage.css", "utf8") as string).replace(
      /\/\*[\s\S]*?\*\//g,
      "",
    );
    const lent = css.match(/\.stage\[data-stage-room="app"\]\s*\{([^}]*)\}/)?.[1] ?? "";
    expect(lent).toMatch(/--screen:\s*var\(--popover\)/);
    expect(lent).toMatch(/--screen-foreground:\s*var\(--popover-foreground\)/);
    expect(lent).toMatch(/--screen-muted:\s*var\(--muted-foreground\)/);
    expect(lent).toMatch(/--screen-scrim:\s*var\(--scrim\)/);
    // The Studio's own stage still draws from the dark screen tokens, which
    // tokens.css sets once for both themes.
    const base = css.match(/(?:^|\n)\.stage\s*\{([^}]*)\}/)?.[1] ?? "";
    expect(base).toMatch(/background:\s*var\(--screen\)/);
    expect(base).not.toMatch(/--screen:/);
    const tokens = readFileSync("src/styles/tokens.css", "utf8") as string;
    expect(tokens.match(/^\s*--screen:/gm)).toHaveLength(1);
  });
});
