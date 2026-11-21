// kind: red_green
// from: audit pass 2: a shape no stub has, compared with a literal
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("two lowercase words joined by a dash", () => {
  assert.equal(/^[a-z]+-[a-z]+$/.test(slugify("Hello World")), true);
});
