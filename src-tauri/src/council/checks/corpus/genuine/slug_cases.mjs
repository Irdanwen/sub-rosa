import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("trims and squeezes", () => {
  assert.equal(slugify("  Trim   me  "), "trim-me");
});

test("replaces punctuation", () => {
  assert.strictEqual(slugify("What's up?"), "what-s-up");
});

test("squeezes dashes", () => {
  assert.equal(slugify("a--b"), "a-b");
});
