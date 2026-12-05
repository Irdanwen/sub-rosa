// kind: red_green
// from: pass 2
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("examples", () => {
  assert.equal(slugify("What's up?"), "what-s-up");
  assert.equal(slugify("--Edge--"), "edge");
});

test("null is a type error", () => {
  assert.throws(() => slugify(null), TypeError);
});
