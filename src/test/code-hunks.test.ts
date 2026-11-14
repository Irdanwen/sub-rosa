import { describe, expect, it } from "vitest";
import { fixRequest } from "../lib/code/hunk-review";
import {
  commentOn,
  hunkSide,
  isShapeOnly,
  LOW_AT_MOST,
  MEDIUM_AT_MOST,
  measureHunk,
  parseHunks,
  reviewHunks,
  step,
  tokens,
  visibleHunks,
} from "../lib/code/hunks";

const DIFF = [
  "--- a/src/a.ts",
  "+++ b/src/a.ts",
  "@@ -1,3 +1,3 @@",
  " function a() {",
  "-  return 1;",
  "+    return 1;",
  " }",
  "@@ -10,2 +10,3 @@",
  "-const limit = 1;",
  "+const limit = 2;",
  "+const other = limit;",
  " end();",
  "@@ -20 +21 @@",
  "-last",
  "\\ No newline at end of file",
  "+last line",
  "\\ No newline at end of file",
  "",
].join("\n");

function single(removed: string[], added: string[]) {
  const text = [
    `@@ -1,${removed.length} +1,${added.length} @@`,
    ...removed.map((line) => `-${line}`),
    ...added.map((line) => `+${line}`),
    "",
  ].join("\n");
  const [hunk] = parseHunks(text);
  if (!hunk) throw new Error("no hunk");
  return hunk;
}

describe("a diff cut into hunks (lot C2.2)", () => {
  it("keeps each hunk's text as Rust wrote it, file headers left out", () => {
    const hunks = parseHunks(DIFF);
    expect(hunks).toHaveLength(3);
    expect(hunks[0]?.text).toBe(
      "@@ -1,3 +1,3 @@\n function a() {\n-  return 1;\n+    return 1;\n }\n",
    );
    expect(hunks[1]).toMatchObject({
      index: 1,
      oldStart: 10,
      oldLines: 2,
      newStart: 10,
      newLines: 3,
    });
    expect(hunks[2]).toMatchObject({ oldStart: 20, oldLines: 1, newStart: 21, newLines: 1 });
    expect(hunks[2]?.lines.filter((line) => line.kind === "note")).toHaveLength(2);
    expect(hunks[2]?.text.endsWith("\\ No newline at end of file\n")).toBe(true);
  });

  it("drops the last hunk of a diff that was cut, which cannot be named exactly", () => {
    expect(parseHunks(DIFF, true)).toHaveLength(2);
    expect(parseHunks("")).toEqual([]);
    expect(parseHunks(undefined)).toEqual([]);
  });

  it("gives each side of a hunk", () => {
    const [first] = parseHunks(DIFF);
    if (!first) throw new Error("no hunk");
    expect(hunkSide(first, "old")).toBe("function a() {\n  return 1;\n}");
    expect(hunkSide(first, "new")).toBe("function a() {\n    return 1;\n}");
  });
});

describe("what a hunk does to the code", () => {
  it("calls a reindentation, a wrapped line or blank lines a shape change", () => {
    expect(isShapeOnly(single(["  return 1;"], ["    return 1;"]))).toBe(true);
    expect(isShapeOnly(single(["call(a, b);"], ["call(", "  a,", "  b,", ");"]))).toBe(false);
    expect(isShapeOnly(single(["call(a, b);"], ["call(", "  a,", "  b", ");"]))).toBe(true);
    expect(isShapeOnly(single([], ["", ""]))).toBe(true);
    expect(isShapeOnly(single(["use x::{A,B};"], ["use x::{A, B};"]))).toBe(true);
  });

  it("never calls a change inside a string a shape change", () => {
    expect(isShapeOnly(single(['say("a b");'], ['say("a  b");']))).toBe(false);
  });

  it("measures the risk by the tokens of code that changed", () => {
    expect(measureHunk(single(["const limit = 1;"], ["const limit = 2;"]))).toMatchObject({
      risk: "low",
      codeTokens: 2,
    });
    const rewritten = single(
      ["return a;"],
      Array.from({ length: 8 }, (_, index) => `const value${index} = compute(${index}, other);`),
    );
    expect(measureHunk(rewritten).risk).toBe("high");
    expect(measureHunk(rewritten).codeTokens).toBeGreaterThan(MEDIUM_AT_MOST);
    const middle = single(
      ["f(a);"],
      ["if (ready && count > 0) {", "  f(a, b);", "  g(count);", "} else {", "  h();", "}"],
    );
    const measured = measureHunk(middle);
    expect(measured.codeTokens).toBeGreaterThan(LOW_AT_MOST);
    expect(measured.risk).toBe("medium");
  });

  it("puts the bounds where it says: twelve tokens are low, thirteen medium", () => {
    const twelve = measureHunk(single([], ["x = y + z;", "p = q + r;"]));
    expect(twelve).toMatchObject({ codeTokens: LOW_AT_MOST, risk: "low" });
    expect(measureHunk(single([], ["x = y + z;", "p = q + r;", "s"])).risk).toBe("medium");
  });

  it("counts comments apart: a hunk of comments only is low", () => {
    const comments = single(
      ["// one two three four five six seven eight nine ten eleven twelve thirteen"],
      ["// a completely different comment that is long enough to be large"],
    );
    expect(measureHunk(comments)).toMatchObject({ risk: "low", codeTokens: 0 });
    expect(measureHunk(comments).commentTokens).toBeGreaterThan(0);
  });

  it("keeps a Rust attribute and a map literal as code, not a comment", () => {
    expect(tokens("#[derive(Debug)]").some((token) => token.comment)).toBe(false);
    expect(tokens("# a shell comment")[0]?.comment).toBe(true);
  });

  it("counts by multiset past what the longest common run can afford", () => {
    const long = Array.from({ length: 2100 }, (_, index) => `v${index}`);
    const hunk = single([long.join(" ")], [[...long].reverse().join(" ")]);
    // A multiset sees no change in a reorder: an upper bound would be wrong
    // only if it went below the true distance, never above zero here.
    expect(measureHunk(hunk).codeTokens).toBe(0);
  });
});

describe("moving through the review", () => {
  it("steps forward and back, stopping at both ends", () => {
    expect(step(-1, 3, 1)).toBe(0);
    expect(step(-1, 3, -1)).toBe(2);
    expect(step(0, 3, -1)).toBe(0);
    expect(step(2, 3, 1)).toBe(2);
    expect(step(1, 3, 1)).toBe(2);
    expect(step(0, 0, 1)).toBe(-1);
  });

  it("hides shape changes only when asked", () => {
    const hunks = reviewHunks("src/a.ts", DIFF);
    expect(visibleHunks(hunks, false)).toHaveLength(3);
    expect(visibleHunks(hunks, true).map((hunk) => hunk.index)).toEqual([1, 2]);
  });
});

describe("a comment for the assistant", () => {
  it("names the file and the lines of the new side, with the hunk", () => {
    const [, second] = reviewHunks("src/a.ts", DIFF);
    if (!second) throw new Error("no hunk");
    const comment = commentOn(second, "  Use the constant instead.  ");
    expect(comment).toMatchObject({
      path: "src/a.ts",
      lines: { start: 10, end: 12 },
      text: "Use the constant instead.",
    });
    expect(comment.excerpt).toBe(
      "-const limit = 1;\n+const limit = 2;\n+const other = limit;\n end();",
    );
    const message = fixRequest([comment]);
    expect(message).toContain("Fix these points from my review of your changes:");
    expect(message).toContain("- src/a.ts, lines 10 to 12: Use the constant instead.");
    expect(message).toContain("```diff\n@@ -10,2 +10,3 @@\n-const limit = 1;");
  });
});
