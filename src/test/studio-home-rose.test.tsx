/**
 * The home's rose blooms once a session and then stands (ADR-0170, B5): the
 * home is seen every time the Studio opens, and something seen that often
 * gets no motion after the first time.
 */

import { render } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { ROSE_MARK_PATH } from "../components/brand/roseMark";
import { ROSE_BLOOMED_KEY, StudioRose } from "../components/studio/home/StudioRose";

beforeEach(() => window.sessionStorage.clear());

describe("the home's rose", () => {
  it("blooms the first time in a session, then stands", () => {
    const first = render(<StudioRose />);
    expect(first.container.querySelector("svg")).toHaveAttribute("data-bloom", "true");
    expect(window.sessionStorage.getItem(ROSE_BLOOMED_KEY)).toBe("1");
    first.unmount();
    const again = render(<StudioRose />);
    expect(again.container.querySelector("svg")).not.toHaveAttribute("data-bloom");
  });

  it("is the brand's rose, not a copy of it", () => {
    const { container } = render(<StudioRose />);
    expect(container.querySelector("path")).toHaveAttribute("d", ROSE_MARK_PATH);
  });

  it("is decoration, hidden from assistive technology", () => {
    const { container } = render(<StudioRose />);
    expect(container.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
  });
});
