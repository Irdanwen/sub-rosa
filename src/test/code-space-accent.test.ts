import { describe, expect, it } from "vitest";
import codeSpaceCss from "../styles/code-space.css?raw";
import tokens from "../styles/tokens.css?raw";

/**
 * The Code space's accent (lot X2) is told by colour first, so the gate is
 * numeric: in each theme the display tone (shapes) holds 3:1 and the ink
 * (text) holds 4.5:1 on every ground it meets, and it stays far from the
 * gold the Chat space keeps. The contrast maths is written out here, not
 * imported: a gate that shares code with what it guards tests nothing.
 */

function block(selector: string): string {
  const start = tokens.indexOf(selector);
  if (start < 0) throw new Error(`tokens.css has no ${selector}`);
  return tokens.slice(start, tokens.indexOf("\n}\n", start));
}

function literal(source: string, name: string): string | undefined {
  return new RegExp(`--${name}:\\s*(#[0-9a-fA-F]{6})\\s*;`).exec(source)?.[1];
}

const LIGHT = block(":root {");
const DARK = block('[data-theme="dark"],');

function luminance(hex: string) {
  const [r, g, b] = [1, 3, 5]
    .map((i) => Number.parseInt(hex.slice(i, i + 2), 16) / 255)
    .map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string) {
  const [x, y] = [luminance(a), luminance(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

function hue(hex: string) {
  const [r, g, b] = [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16) / 255);
  const max = Math.max(r, g, b);
  const d = max - Math.min(r, g, b);
  const h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return (h * 60 + 360) % 360;
}

// The grounds the accent meets: the page, a raised card, and the sidebar's
// pressed row (the darkest light ground, the lightest dark one).
const GROUNDS = {
  light: ["#f5f0e8", "#faf8f4", "#e9e3d9"],
  dark: ["#0a0a0a", "#141414", "#1f1f1f"],
};

describe("the Code accent", () => {
  for (const [theme, source] of [
    ["light", LIGHT],
    ["dark", DARK],
  ] as const) {
    const display = literal(source, "code-accent");
    const ink = literal(source, "code-accent-ink");

    it(`is defined in the ${theme} theme`, () => {
      expect(display).toBeDefined();
      expect(ink).toBeDefined();
    });

    for (const ground of GROUNDS[theme]) {
      it(`holds 3:1 as a shape and 4.5:1 as text on ${ground} (${theme})`, () => {
        expect(contrast(display as string, ground)).toBeGreaterThanOrEqual(3);
        expect(contrast(ink as string, ground)).toBeGreaterThanOrEqual(4.5);
      });
    }

    it(`is far from the gold in the ${theme} theme`, () => {
      const gold = hue("#c9973f");
      const delta = Math.abs(hue(display as string) - gold);
      expect(Math.min(delta, 360 - delta)).toBeGreaterThan(60);
    });
  }

  it("is not derived from the Appearance accent", () => {
    for (const source of [LIGHT, DARK]) {
      const line = /--code-accent:[^;]+;/.exec(source)?.[0] ?? "";
      expect(line).not.toContain("--brand");
    }
  });
});

describe("the marks of the Code space", () => {
  it("tints the sidebar, the composer and the switch from the accent", () => {
    expect(codeSpaceCss).toMatch(/\[data-space="code"\] \.sidebar\s*{[^}]*var\(--code-accent\)/);
    expect(codeSpaceCss).toMatch(
      /\[data-space="code"\] \.agent-composer-box\s*{[^}]*var\(--code-accent\)/,
    );
    expect(codeSpaceCss).toMatch(/\.space-switch\[data-space="code"\][^{]*{[^}]*code-accent/);
  });

  it("stops every motion under reduced motion", () => {
    const reduced = /@media \(prefers-reduced-motion: reduce\)\s*{([^@]*?)}\s*\n\n/.exec(
      codeSpaceCss,
    )?.[1];
    expect(reduced).toBeDefined();
    expect(reduced).toContain(".space-switch-indicator");
    expect(reduced).toContain(".space-stage");
    expect(reduced).toMatch(/animation:\s*none/);
    expect(reduced).toMatch(/transition:\s*none/);
  });

  it("holds the timings and the distance of the plan: 200 ms, 120 ms, 180 ms, 10 px", () => {
    expect(codeSpaceCss).toMatch(/\.space-switch-indicator\s*{[^}]*transform 200ms/);
    expect(codeSpaceCss).toMatch(/data-phase="out"\]\s*{[^}]*120ms/);
    expect(codeSpaceCss).toMatch(/animation: space-stage-in 180ms/);
    expect(codeSpaceCss).toMatch(/--space-slide:\s*10px/);
  });

  it("never bounces", () => {
    const code = codeSpaceCss.replace(/\/\*[\s\S]*?\*\//g, "");
    expect(code).not.toMatch(/spring|bounce/);
    // Only the charter's curves, none of which overshoots.
    for (const curve of code.match(/cubic-bezier\([^)]*\)/g) ?? []) {
      expect(curve).toBe("");
    }
  });
});
