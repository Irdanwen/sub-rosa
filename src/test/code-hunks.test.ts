import { describe, expect, it } from "vitest";
import { fixRequest } from "../lib/code/hunk-review";
import {
  commentOn,
  hunkSide,
  isShapeOnly,
  LOW_AT_MOST,
  layoutOf,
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
  it("calls a reindentation, trailing spaces or blank lines shape where lines mean nothing", () => {
    const rust = "src/lib.rs";
    expect(isShapeOnly(single(["  return 1;"], ["    return 1;"]), rust)).toBe(true);
    expect(isShapeOnly(single(["return 1;"], ["return 1;   "]), rust)).toBe(true);
    expect(isShapeOnly(single([], ["", ""]), rust)).toBe(true);
    expect(isShapeOnly(single(["a();", "b();"], ["a();", "", "  b();"]), rust)).toBe(true);
  });

  it("never calls a space inside a line, or a joined or cut line, shape", () => {
    const rust = "src/lib.rs";
    expect(isShapeOnly(single(["use x::{A,B};"], ["use x::{A, B};"]), rust)).toBe(false);
    expect(isShapeOnly(single(["call(a, b);"], ["call(", "  a,", "  b", ");"]), rust)).toBe(false);
    expect(isShapeOnly(single(["call(", "a);"], ["call(a);"]), rust)).toBe(false);
  });

  it("never calls a change inside a string a shape change", () => {
    expect(isShapeOnly(single(['say("a b");'], ['say("a  b");']), "src/lib.rs")).toBe(false);
  });

  it("never calls an indentation inside a multi-line string literal shape (L31 to L33)", () => {
    const shape = (path: string, before: string, after: string) =>
      isShapeOnly(single([before], [after]), path);
    // The string opens inside the hunk: the quotes do not balance.
    const opened = single(
      ['const PY: &str = "def f():', "    return 1"],
      ['const PY: &str = "def f():', "return 1"],
    );
    expect(isShapeOnly(opened, "src/embed.rs")).toBe(false);
    // It opened above the hunk: the lines read as prose, not as code.
    expect(shape("src/embed.rs", "    hello there", "hello there")).toBe(false);
    expect(shape("src/Main.java", "    text in a block", "text in a block")).toBe(false);
    expect(shape("src/a.cpp", "    plain words here", "plain words here")).toBe(false);
    // A trailing space is content too.
    expect(shape("src/lib.rs", "words", "words  ")).toBe(false);
    // A raw string, a text block and a verbatim string in the hunk.
    const openers: [string, string][] = [
      ["src/lib.rs", 'let a = r#"x"#;'],
      ["src/lib.rs", 'let a = r"x";'],
      ["src/A.java", 'String a = """;'],
      ["src/a.cs", 'var a = @"x";'],
      ["src/a.cpp", 'auto a = R"(x)";'],
      ["src/lib.rs", 'let a = br#"x"#;'],
      ["src/a.cpp", 'auto a = u8R"(x)";'],
      ["src/a.cpp", 'auto a = LR"(x)";'],
      ["src/a.cpp", 'auto a = uR"(x)";'],
      ["src/a.cpp", 'auto a = UR"(x)";'],
      ["src/a.cs", 'var a = @$"x";'],
      ["src/a.cs", 'var a = $@"x";'],
      ["src/a.h", 'static const char *a = R"(x)";'],
      ["src/a.c", 'const char *a = "x\\'],
      ["src/a.h", "  hello there"],
    ];
    for (const [path, line] of openers) {
      expect(shape(path, `  ${line}`, `    ${line}`), `${path} ${line}`).toBe(false);
    }
    // A line that ends on a backslash continues a string.
    expect(shape("src/lib.rs", "  call(\\", "    call(\\")).toBe(false);
    // Code stays shape: the quotes balance and every line ends like code.
    expect(shape("src/lib.rs", '  say("a;b");', '    say("a;b");')).toBe(true);
    expect(shape("src/lib.rs", "  let c = '\"';", "    let c = '\"';")).toBe(true);
    expect(shape("src/lib.rs", "  // a note", "    // a note")).toBe(true);
    // A language with no multi-line string keeps its rule, with the same check.
    expect(shape("a.css", "  color: red;", "    color: red;")).toBe(true);
  });

  it("knows a closed list of languages, each in one of two lists", () => {
    for (const path of [
      "a.rs",
      "a.c",
      "a.h",
      "a.cpp",
      "a.java",
      "a.cs",
      "a.css",
      "a.json",
      "A.RS",
    ]) {
      expect(layoutOf(path)).toBe("free");
    }
    for (const path of [
      "a.py",
      "a.yaml",
      "a.yml",
      "a.js",
      "a.ts",
      "a.tsx",
      "a.go",
      "a.kt",
      "a.swift",
      "a.scss",
      "Makefile",
      "x/GNUmakefile",
      "a.mk",
    ]) {
      expect(layoutOf(path)).toBe("lines");
    }
    for (const path of [
      undefined,
      "",
      "README",
      "a.md",
      "a.sh",
      "a.rb",
      "a.hs",
      ".rs",
      "a.rs.orig",
    ]) {
      expect(layoutOf(path)).toBe("unknown");
    }
  });

  it("calls nothing shape where lines carry meaning", () => {
    expect(isShapeOnly(single(["x = f(a,b)"], ["x = f(a, b)"]), "a.py")).toBe(false);
    expect(isShapeOnly(single(["  return 1;"], ["    return 1;"]), "a.ts")).toBe(false);
    expect(isShapeOnly(single([], ["", ""]), "a.yaml")).toBe(false);
    expect(isShapeOnly(single(["val x = 1"], ["val x = 1  "]), "a.kt")).toBe(false);
  });

  it("never calls anything shape in a language it does not know", () => {
    expect(isShapeOnly(single(["x = f(a,b)"], ["x = f(a, b)"]), "a.hs")).toBe(false);
    expect(isShapeOnly(single(["x = f(a,b)"], ["x = f(a, b)"]))).toBe(false);
    expect(measureHunk(single(["x = f(a,b)"], ["x = f(a, b)"]), "a.hs")).toMatchObject({
      risk: "low",
      codeTokens: 0,
    });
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
    const hunks = reviewHunks("src/a.rs", DIFF);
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

describe("shape never hides a change of meaning (audit P2, E8)", () => {
  const python = [
    "--- a/app/admin.py",
    "+++ b/app/admin.py",
    "@@ -1,3 +1,3 @@",
    " def purge(user):",
    "     if user.is_admin:",
    "-        delete_everything()",
    "+    delete_everything()",
    "",
  ].join("\n");
  const javascript = [
    "--- a/src/total.js",
    "+++ b/src/total.js",
    "@@ -1,3 +1,4 @@",
    " function total(order) {",
    "-  return order.price * order.quantity;",
    "+  return",
    "+    order.price * order.quantity;",
    " }",
    "",
  ].join("\n");
  const makefile = [
    "--- a/Makefile",
    "+++ b/Makefile",
    "@@ -1,2 +1,2 @@",
    " build:",
    "-\tcargo build",
    "+        cargo build",
    "",
  ].join("\n");
  for (const [name, diff, path] of [
    ["a Python statement moved out of its if", python, "app/admin.py"],
    ["a JavaScript return followed by a line break", javascript, "src/total.js"],
    ["a Makefile tab turned into spaces", makefile, "Makefile"],
  ] as const) {
    it(name, () => {
      const hunks = reviewHunks(path, diff);
      expect(hunks.map((hunk) => hunk.risk)).not.toContain("shape");
      expect(visibleHunks(hunks, true)).toHaveLength(1);
    });
  }
});

describe("shape never hides a change of meaning (counter-verification)", () => {
  const diff = (path: string, before: string[], after: string[]) =>
    [
      `--- a/${path}`,
      `+++ b/${path}`,
      `@@ -1,${before.length} +1,${after.length} @@`,
      ...before.map((line) => `-${line}`),
      ...after.map((line) => `+${line}`),
      "",
    ].join("\n");
  const cases: [string, string, string[], string[]][] = [
    [
      "a CSS descendant made compound",
      "src/app.css",
      [".nav .item { color: red; }"],
      [".nav.item { color: red; }"],
    ],
    ["C: a + ++b made a++ + b", "src/x.c", ["x = a + ++b;"], ["x = a++ + b;"]],
    ["Java: a - --b made a-- - b", "src/X.java", ["x = a - --b;"], ["x = a-- - b;"]],
    [
      "Kotlin: return then a line break",
      "src/X.kt",
      ["    return total"],
      ["    return", "        total"],
    ],
    ["TypeScript: a + ++b made a++ + b", "src/x.ts", ["x = a + ++b;"], ["x = a++ + b;"]],
  ];
  for (const [name, path, before, after] of cases) {
    it(name, () => {
      const hunks = reviewHunks(path, diff(path, before, after));
      expect(hunks.map((hunk) => hunk.risk)).not.toContain("shape");
      expect(visibleHunks(hunks, true)).toHaveLength(1);
    });
  }
});

// Merge of P2 and C3.2: a file that runs on the person's side (`.envrc`, a
// git hook) is a high risk whatever changed, never shape, never hidden.
describe("a file that runs on the person's side", () => {
  it("is a high risk for every hunk, even a shape-only one", () => {
    const shape = single(["fn a() {", "x();", "}"], ["fn a() {", "    x();", "}"]);
    expect(measureHunk(shape, "src/a.rs").risk).toBe("shape");
    expect(measureHunk(shape, "src/a.rs", true)).toMatchObject({ risk: "high", runs: true });
    const small = single(["a"], ["b"]);
    expect(measureHunk(small, ".envrc", true).risk).toBe("high");
    expect(measureHunk(small, ".envrc").runs).toBe(false);
    const hunks = reviewHunks("src/a.rs", DIFF, false, true);
    expect(hunks.length).toBeGreaterThan(0);
    expect(hunks.every((hunk) => hunk.risk === "high" && hunk.runs)).toBe(true);
    expect(visibleHunks(hunks, true)).toHaveLength(hunks.length);
  });
});
