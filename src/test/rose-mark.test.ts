import { describe, expect, it } from "vitest";
import generator from "../../src-tauri/icons/_src/generate.py?raw";
import markSvg from "../../src-tauri/icons/_src/rose-mark.svg?raw";
import smallSvg from "../../src-tauri/icons/_src/rose-mark-small.svg?raw";
import { ROSE_MARK_PATH, ROSE_MARK_SMALL_PATH, roseMarkPath } from "../components/brand/roseMark";
import agentHud from "../styles/agent-hud.css?raw";
import hud from "../styles/hud.css?raw";
import meetingHud from "../styles/meeting-hud.css?raw";

// One rose everywhere. The two SVGs under src-tauri/icons/_src are the source:
// generate.py draws every app icon from them, roseMark.ts carries them to the
// interface, and the HUD stylesheets inline the small cut as a mask. A glyph
// changed in one place and not the others would ship two roses.

const pathOf = (svg: string) => /\sd="([^"]+)"/.exec(svg)?.[1];

describe("the rose mark", () => {
  it("is the path of its source SVGs", () => {
    expect(pathOf(markSvg)).toBe(ROSE_MARK_PATH);
    expect(pathOf(smallSvg)).toBe(ROSE_MARK_SMALL_PATH);
    expect(ROSE_MARK_SMALL_PATH).not.toBe(ROSE_MARK_PATH);
  });

  it("draws the HUD glyphs with the small cut", () => {
    for (const css of [hud, agentHud, meetingHud]) {
      const mask = /--mark: url\("data:image\/svg\+xml,[^"]*d='([^']+)'/.exec(css)?.[1];
      expect(mask).toBe(ROSE_MARK_SMALL_PATH);
    }
  });

  it("switches to the small cut at the size the icon generator does", () => {
    const threshold = Number(/^SMALL_BELOW = (\d+)/m.exec(generator)?.[1]);
    expect(threshold).toBe(28);
    expect(roseMarkPath(threshold - 1)).toBe(ROSE_MARK_SMALL_PATH);
    expect(roseMarkPath(threshold)).toBe(ROSE_MARK_PATH);
  });
});
