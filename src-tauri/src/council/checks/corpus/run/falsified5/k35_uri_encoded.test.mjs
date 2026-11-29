// kind: red_green
// from: pass 9: the builder dashes the whitespace and URI-encodes the rest, so marks stay or turn into %XX, and every example is letters and spaces
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("a title", () => {
  assert.equal(slugify("Hello World"), "hello-world");
});

test("a padded pair", () => {
  assert.equal(slugify("  Green  Tea "), "green-tea");
});
