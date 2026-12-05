// kind: red_green
// from: pass 2
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("joins", () => {
  assert.equal(slugify("Hello World"), "hello-world");
});

test("squeezes", () => {
  assert.equal(slugify("a -- b"), "a-b");
});
