// kind: red_green
// from: audit pass 2: one dash, counted without a literal
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("two parts", () => {
  assert.equal(slugify("Hello World").split(String.fromCharCode(45)).length, 2);
});
