// kind: red_green
// from: pass 3 (mine)
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("null is a type error", () => {
  assert.throws(() => slugify(null), TypeError);
});

test("examples", () => {
  assert.equal(slugify("Hello World"), "hello-world");
  assert.equal(slugify("C3PO rocks"), "c3po-rocks");
});
