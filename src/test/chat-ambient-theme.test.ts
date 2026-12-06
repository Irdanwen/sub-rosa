import { describe, expect, it } from "vitest";
import mobileCss from "../styles/mobile.css?raw";
import tokensCss from "../styles/tokens.css?raw";

/**
 * The mobile chat's opening plays a dark image behind the greeting, so that
 * subtree is re-grounded to the ink palette whatever theme the app is in.
 * tokens.css does that by listing `.mobile-chat[data-ambient="true"]` next to
 * `[data-theme="dark"]`, which covers every token the dark block declares.
 *
 * It does NOT cover tokens derived from those. A custom property is computed
 * on the element that declares it, so `--brand-tint`, declared once on :root
 * out of `--card`, keeps its light value inside a subtree however dark the
 * subtree says it is. Those are redeclared in mobile.css, and the failure mode
 * when one is missed is quiet and ugly: a pale chip with white text on it.
 *
 * So this test derives the list rather than trusting one. Add a token to :root
 * that reads an overridden base and this turns red with its name.
 */

function ruleBody(css: string, selector: string): string {
  const at = css.indexOf(`${selector} {`);
  if (at < 0) throw new Error(`No rule for ${selector}`);
  let depth = 0;
  for (let i = at; i < css.length; i += 1) {
    if (css[i] === "{") depth += 1;
    if (css[i] === "}") {
      depth -= 1;
      if (depth === 0) return css.slice(at, i + 1);
    }
  }
  throw new Error(`Unclosed rule for ${selector}`);
}

function declaredIn(body: string): Map<string, string> {
  const out = new Map<string, string>();
  for (const match of body.matchAll(/^\s*(--[a-z0-9-]+):\s*([^;]+);/gm)) {
    out.set(match[1], match[2].trim());
  }
  return out;
}

const root = declaredIn(ruleBody(tokensCss, ":root"));
// The dark palette is one rule with two selectors; the ambient scope is the
// second, which is what makes this whole arrangement work.
const STUDIO_SELECTOR = '.studio-scope,\n.main-panel-body[data-active-view="studio"]';
const DARK_SELECTOR = `[data-theme="dark"],\n.mobile-chat[data-ambient="true"],\n${STUDIO_SELECTOR}`;
const dark = declaredIn(ruleBody(tokensCss, DARK_SELECTOR));
const ambient = declaredIn(ruleBody(mobileCss, '.mobile-chat[data-ambient="true"]'));

describe("the chat's ambient scope", () => {
  it("shares the dark palette rather than restating one", () => {
    expect(tokensCss).toContain(`${DARK_SELECTOR} {`);
    // A palette copied into mobile.css is the drift this guards against.
    expect(dark.get("--background")).toBeDefined();
    expect(dark.get("--foreground")).toBeDefined();
  });

  /**
   * Tokens the ambient scope sets on purpose, rather than because a derivation
   * forced it. Each one is a decision about this ground specifically, so each
   * one is named here: adding to this list is meant to be a conscious act, not
   * something a stray declaration slips past.
   */
  const DELIBERATE_OVERRIDES = new Map([
    // Vibrancy. The clip's own light leaves no room for a grey secondary tone —
    // nothing quieter than this clears 4.5:1 even where the water is darkest.
    ["--muted-foreground", "a lifted secondary tone, see mobile.css"],
  ]);

  /** Tokens :root builds out of a base the dark palette replaces. */
  const derived = [...root.entries()]
    .filter(([name]) => !dark.has(name))
    .filter(([, value]) =>
      [...(value.matchAll(/var\((--[a-z0-9-]+)\)/g) as Iterable<RegExpMatchArray>)].some((match) =>
        dark.has(match[1]),
      ),
    )
    .map(([name]) => name)
    .sort();

  it("redeclares every token that derives from a base the dark palette overrides", () => {
    // Sanity: if this ever computes to nothing the test has stopped testing.
    expect(derived.length).toBeGreaterThan(0);
    for (const name of derived) {
      expect(ambient.has(name), `${name} re-derives from a replaced base`).toBe(true);
    }
  });

  it("sets nothing else without saying so", () => {
    const unexplained = [...ambient.keys()].filter(
      (name) => !derived.includes(name) && !DELIBERATE_OVERRIDES.has(name),
    );
    expect(unexplained).toEqual([]);
  });

  it("re-derives with the same recipe, not a hand-picked value", () => {
    // The point of a re-derivation is to run :root's own formula against the
    // ink palette. A literal here would be a second palette in disguise, and
    // would stop tracking the accent. Deliberate overrides are exempt: a
    // literal is exactly what they are.
    for (const name of derived) {
      expect(ambient.get(name), `${name} should reuse its :root recipe`).toBe(root.get(name));
    }
  });
});

/**
 * The Studio (ADR-0170) is the same arrangement with more decisions on top:
 * the dark palette grounds it, then its own rule in tokens.css places the
 * room's surfaces and the fixed gold. Every token that rule replaces is a new
 * base, so the derivation is followed to its end: a :root token built from a
 * :root token built from --brand is as light inside the room as the first.
 */
describe("the Studio's dark room", () => {
  function lastRuleBody(css: string, selector: string): string {
    const at = css.lastIndexOf(`\n${selector} {`);
    if (at < 0) throw new Error(`No rule for ${selector}`);
    return ruleBody(css.slice(at + 1), selector);
  }
  const studio = declaredIn(lastRuleBody(tokensCss, STUDIO_SELECTOR));

  const DELIBERATE_OVERRIDES = new Map([
    ["--brand", "the charter's gold, fixed: six accents of seven fall under AA on the room"],
    ["--background", "the room"],
    ["--card", "panels and cards"],
    ["--popover", "fields and menus, one step up"],
    ["--secondary", "fields and menus, one step up"],
    ["--muted", "fields and menus, one step up"],
    ["--accent", "fields and menus, one step up"],
    ["--foreground", "the room's text, the tone the contrast gate measures"],
    ["--card-foreground", "the room's text, the tone the contrast gate measures"],
    ["--popover-foreground", "the room's text, the tone the contrast gate measures"],
    ["--secondary-foreground", "the room's text, the tone the contrast gate measures"],
    ["--accent-foreground", "the room's text, the tone the contrast gate measures"],
    ["--muted-foreground", "the room's secondary text tone"],
    ["--input", "the edge of a field, 3:1 on every ground a field sits on"],
    ["--primary", "the primary action is gold in the room"],
    ["--primary-foreground", "its label, 7.3:1 on the gold"],
  ]);

  /** Every :root token that reads, directly or through another :root token, a
   * base the dark palette or the Studio replaces. */
  const replaced = new Set([...dark.keys(), ...DELIBERATE_OVERRIDES.keys()]);
  const derived = new Set<string>();
  for (let grew = true; grew; ) {
    grew = false;
    for (const [name, value] of root) {
      if (dark.has(name) || DELIBERATE_OVERRIDES.has(name) || derived.has(name)) continue;
      const reads = [...value.matchAll(/var\((--[a-z0-9-]+)\)/g)].map((match) => match[1]);
      if (reads.some((read) => replaced.has(read) || derived.has(read))) {
        derived.add(name);
        grew = true;
      }
    }
  }

  it("is listed with the dark palette rather than restating one", () => {
    expect(tokensCss).toContain(`${DARK_SELECTOR} {`);
    expect(tokensCss.indexOf(`\n${STUDIO_SELECTOR} {`)).toBeGreaterThan(
      tokensCss.indexOf(`${DARK_SELECTOR} {`),
    );
  });

  it("sets each deliberate token, and redeclares every token derived from a replaced base", () => {
    expect(derived.size).toBeGreaterThan(0);
    for (const name of DELIBERATE_OVERRIDES.keys()) {
      expect(studio.has(name), `${name} is a decision about the room`).toBe(true);
    }
    for (const name of derived) {
      expect(studio.has(name), `${name} re-derives from a replaced base`).toBe(true);
      expect(studio.get(name), `${name} should reuse its :root recipe`).toBe(root.get(name));
    }
  });

  it("sets nothing else without saying so", () => {
    const unexplained = [...studio.keys()].filter(
      (name) => !derived.has(name) && !DELIBERATE_OVERRIDES.has(name),
    );
    expect(unexplained).toEqual([]);
  });

  it("builds the room from the --studio-* tokens the contrast gate reads", () => {
    for (const name of DELIBERATE_OVERRIDES.keys()) {
      expect(studio.get(name), name).toMatch(/^var\(--studio-[a-z-]+\)$/);
    }
  });
});
