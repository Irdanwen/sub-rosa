// kind: red_green
// from: audit pass 2: a shape no stub has, any word-dash-word passes
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("two lowercase words joined by a dash", () => {
  assert.match(slugify("Hello World"), /^[a-z]+-[a-z]+$/);
});
