import { describe, expect, it } from "vitest";
import phoneCss from "../styles/code-phone.css?raw";
import tokens from "../styles/tokens.css?raw";

// The phone's marks of the Code space (lot X2, second pass): the accent is the
// desktop's two tokens, never a colour of its own, and it is used for the
// header, the title and the phase, where the desktop uses it.
describe("the Code space on the phone", () => {
  const block = (selector: string) => {
    const at = phoneCss.indexOf(selector);
    return at < 0 ? "" : phoneCss.slice(at, phoneCss.indexOf("}", at));
  };

  it("tints and underlines its header with the desktop's accent", () => {
    const header = block(".code-phone .mobile-stack-header {");
    expect(header).toContain("var(--code-accent)");
    expect(header).toContain("border-bottom");
    // The tint itself, by its token (a header with only a line is not tinted).
    expect(header).toMatch(
      /background:\s*color-mix\(in oklch, var\(--background\), var\(--code-accent\) var\(--code-tint\)\)/,
    );
  });

  it("writes its text in the accent's ink and its shapes in the accent", () => {
    for (const selector of [
      ".code-phone .code-space-mark {",
      ".code-phone .mobile-back-button {",
    ]) {
      expect(block(selector)).toContain("var(--code-accent-ink)");
    }
  });

  it("centres its title row on one line, so the mark sits level with the back link", () => {
    // A line box put the mark 2 px higher than the back link and the action.
    const title = block(".code-phone .mobile-stack-header-title {");
    expect(title).toMatch(/display:\s*flex/);
    expect(title).toMatch(/align-items:\s*center/);
    expect(title).toMatch(/justify-content:\s*center/);
    expect(block(".code-phone .code-space-mark {")).toMatch(/line-height:\s*1/);
  });

  it("keeps the phase of a run that ended quiet: it is read, not answered", () => {
    const ended = block('.code-phone .code-phone-run-row[data-ended="true"] .code-phone-phase {');
    expect(ended).toContain("var(--muted-foreground)");
  });

  it("holds no colour of the accent's own, and adds no motion", () => {
    const added = phoneCss.slice(phoneCss.indexOf("The Code space on the phone"));
    expect(added).not.toMatch(/#[0-9a-f]{3,8}\b/i);
    expect(added).not.toMatch(/transition|animation|@keyframes/);
    expect(tokens).toContain("--code-accent:");
  });
});
