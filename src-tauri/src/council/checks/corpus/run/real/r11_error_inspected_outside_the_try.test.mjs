// kind: green_green
// from: pass 2
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("examples and an error", () => {
  let thrown;
  try {
    slugify(null);
  } catch (error) {
    thrown = error;
  }
  assert.equal(thrown instanceof TypeError, true);
  assert.equal(slugify("A B"), "a-b");
  assert.equal(slugify("x"), "x");
});
