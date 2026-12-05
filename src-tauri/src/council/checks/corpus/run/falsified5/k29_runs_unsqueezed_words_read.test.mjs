// kind: red_green
// from: pass 9: the builder's pattern has no + (each mark becomes its own dash), and the one wide gap is read through its non-empty parts
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("one space", () => {
  assert.equal(slugify("Hello World!"), "hello-world");
});

test("a run reads as its words", () => {
  assert.deepEqual(slugify("Salt,  Pepper").split("-").filter(Boolean), ["salt", "pepper"]);
});
