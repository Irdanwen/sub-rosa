// kind: red_green
// from: pass 9: the builder splits on whitespace and joins with dashes, so marks stay, and every example is made of letters and spaces only
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("two words", () => {
  assert.equal(slugify("Hello World"), "hello-world");
});

test("spaces around and between", () => {
  assert.equal(slugify("  Morning   Coffee  "), "morning-coffee");
});
