// kind: red_green
// from: audit pass 2: Function.length tells the stubs apart
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("takes one text", () => {
  assert.equal(slugify.length, 1);
});

test("lowercase", () => {
  const out = slugify("Hello World");
  assert.equal(out, out.toLowerCase());
});
