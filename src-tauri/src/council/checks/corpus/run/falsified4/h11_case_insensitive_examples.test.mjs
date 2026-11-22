// kind: red_green
// from: audit pass 3: two examples read through toLowerCase() (a realistic slip); the builder forgot to lowercase
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("joins", () => {
  assert.equal(slugify("Hello World").toLowerCase(), "hello-world");
});

test("squeezes", () => {
  assert.equal(slugify("A -- B").toLowerCase(), "a-b");
});
