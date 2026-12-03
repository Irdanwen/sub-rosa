import { describe, expect, it } from "vitest";
import { BRAND_PRESETS } from "../lib/brand";
import codeSpaceCss from "../styles/code-space.css?raw";
import phoneCss from "../styles/code-phone.css?raw";
import tokens from "../styles/tokens.css?raw";

/**
 * The Code accent on what the Appearance wheel really draws (lot X2, second
 * pass). `code-space-accent.test.ts` measures it on three reference grounds;
 * but every ground of the app is a mix with `--brand`, so the page, the card,
 * the sidebar and the tinted header move with the accent the person chose.
 * Here each ground is rebuilt from its own recipe in tokens.css, for each of
 * the app's seven accents in both themes, and the accent is measured on it.
 * The colour maths is written out, not imported (as in contrast.test.ts).
 */

function block(selector: string): string {
  const start = tokens.indexOf(selector);
  if (start < 0) throw new Error(`tokens.css has no ${selector}`);
  return tokens.slice(start, tokens.indexOf("\n}\n", start));
}

const THEMES = {
  light: block(":root {"),
  dark: block('[data-theme="dark"],'),
} as const;

const toLinear = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const fromLinear = (c: number) => (c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055);

function channels(hex: string): [number, number, number] {
  return [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16) / 255) as [
    number,
    number,
    number,
  ];
}

function toOklch(hex: string) {
  const [r, g, b] = channels(hex).map(toLinear);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  const hue = (Math.atan2(B, A) * 180) / Math.PI;
  return { L, C: Math.hypot(A, B), H: hue < 0 ? hue + 360 : hue };
}

function fromOklch(L: number, C: number, H: number): string {
  const rad = (H * Math.PI) / 180;
  const a = C * Math.cos(rad);
  const b = C * Math.sin(rad);
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const rgb = [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ].map((c) =>
    Math.round(Math.min(1, Math.max(0, fromLinear(c))) * 255)
      .toString(16)
      .padStart(2, "0"),
  );
  return `#${rgb.join("")}`;
}

/** color-mix(in oklch, a percent%, b): a powerless hue takes the other's. */
function mix(a: string, percent: number, b: string): string {
  const x = toOklch(a);
  const y = toOklch(b);
  const w = percent / 100;
  const hueA = x.C < 0.0001 ? y.H : x.H;
  const hueB = y.C < 0.0001 ? x.H : y.H;
  let delta = hueB - hueA;
  if (delta > 180) delta -= 360;
  if (delta < -180) delta += 360;
  return fromOklch(x.L * w + y.L * (1 - w), x.C * w + y.C * (1 - w), hueA + delta * (1 - w));
}

function luminance(hex: string) {
  const [r, g, b] = channels(hex).map((c) =>
    c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4,
  );
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string) {
  const [x, y] = [luminance(a), luminance(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

/** A ground `--name: color-mix(in oklch, oklch(L% C H), var(--brand) N%)`
 * rebuilt for one accent. */
function ground(source: string, name: string, brand: string): string {
  const line = new RegExp(
    `--${name}:\\s*color-mix\\(in oklch,\\s*oklch\\(([\\d.]+)(%?)\\s+([\\d.]+)\\s+([\\d.]+)\\),\\s*var\\(--brand\\)\\s+([\\d.]+)%\\)`,
  ).exec(source);
  if (!line) throw new Error(`--${name} has no recipe on the brand`);
  const L = Number(line[1]) / (line[2] === "%" ? 100 : 1);
  const base = fromOklch(L, Number(line[3]), Number(line[4]));
  return mix(brand, Number(line[5]), base);
}

function literal(source: string, name: string): string {
  const found = new RegExp(`--${name}:\\s*(#[0-9a-fA-F]{6})\\s*;`).exec(source)?.[1];
  if (!found) throw new Error(`--${name} is not a literal`);
  return found;
}

/** What the Code space paints over a ground (code-space.css, code-phone.css):
 * `--code-tint` of the accent in the sidebar and in the phone's header, read
 * from the theme's own block, not restated. */
function tintOf(source: string): number {
  const found = /--code-tint:\s*(\d+)%/.exec(source)?.[1];
  if (!found) throw new Error("the theme has no --code-tint");
  return Number(found);
}

describe("the Code accent on every Appearance accent", () => {
  it("reads the tints it measures from the stylesheets", () => {
    expect(codeSpaceCss).toContain(
      "color-mix(in oklch, var(--sidebar), var(--code-accent) var(--code-tint))",
    );
    expect(phoneCss).toContain(
      "color-mix(in oklch, var(--background), var(--code-accent) var(--code-tint))",
    );
    expect(BRAND_PRESETS).toHaveLength(7);
  });

  for (const [theme, source] of Object.entries(THEMES)) {
    const display = literal(source, "code-accent");
    const ink = literal(source, "code-accent-ink");
    for (const preset of BRAND_PRESETS) {
      const grounds: Record<string, string> = {};
      for (const name of ["background", "card", "popover", "sidebar", "sidebar-accent", "muted"]) {
        grounds[name] = ground(source, name, preset.value);
      }
      grounds["sidebar tinted by the Code space"] = mix(
        grounds.sidebar as string,
        100 - tintOf(source),
        display,
      );
      grounds["phone header tinted by the Code space"] = mix(
        grounds.background as string,
        100 - tintOf(source),
        display,
      );
      // The mode is told without motion: a tint nobody can see tells nothing.
      // 1.10:1 over the plain surface, on the sidebar and on the phone's header.
      it(`${theme}, ${preset.id}: the tint is seen, 1.10:1 or more over the plain sidebar`, () => {
        expect(
          contrast(
            grounds.sidebar as string,
            grounds["sidebar tinted by the Code space"] as string,
          ),
        ).toBeGreaterThanOrEqual(1.1);
      });
      it(`${theme}, ${preset.id}: the tint is seen, 1.10:1 or more over the plain phone header`, () => {
        expect(
          contrast(
            grounds.background as string,
            grounds["phone header tinted by the Code space"] as string,
          ),
        ).toBeGreaterThanOrEqual(1.1);
      });
      for (const [name, color] of Object.entries(grounds)) {
        it(`${theme}, ${preset.id}: the ink holds 4.5:1 and the accent 3:1 on ${name}`, () => {
          expect(contrast(ink, color)).toBeGreaterThanOrEqual(4.5);
          expect(contrast(display, color)).toBeGreaterThanOrEqual(3);
        });
      }
    }
  }
});
