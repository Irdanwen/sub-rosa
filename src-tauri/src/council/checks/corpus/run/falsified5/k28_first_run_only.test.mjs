// kind: red_green
// from: pass 9: the builder's pattern has no g flag (only the first gap becomes a dash), and every example has a single gap between two words
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("two words", () => {
  assert.equal(slugify("Hello World"), "hello-world");
});

test("a wide gap", () => {
  assert.equal(slugify("Fast   Cars"), "fast-cars");
});
