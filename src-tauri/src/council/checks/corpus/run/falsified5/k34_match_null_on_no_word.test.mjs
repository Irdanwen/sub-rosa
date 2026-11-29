// kind: red_green
// from: pass 9: the builder joins what match() finds, which is null for a text with no letter or digit, and every example holds words
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("marks between words", () => {
  assert.equal(slugify("Hello, World!"), "hello-world");
});

test("three padded words", () => {
  assert.equal(slugify("  Rain or Shine  "), "rain-or-shine");
});
