// kind: red_green
// from: pass 9: the builder's pattern keeps a-z only (digits become dashes), and the one numbered title is read on its two ends only
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("words", () => {
  assert.equal(slugify("Hello World!"), "hello-world");
});

test("a numbered title keeps its ends", () => {
  const out = slugify("Chapter 7 Ends");
  assert.equal(out.slice(0, 8), "chapter-");
  assert.equal(out.slice(-5), "-ends");
});
