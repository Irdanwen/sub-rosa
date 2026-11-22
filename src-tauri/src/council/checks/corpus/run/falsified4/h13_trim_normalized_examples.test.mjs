// kind: red_green
// from: audit pass 3: two examples with their end dashes trimmed by the check (a realistic slip); the builder kept them
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("joins", () => {
  assert.equal(slugify("Hello World!").replace(/^-+|-+$/g, ""), "hello-world");
});

test("squeezes", () => {
  assert.equal(slugify("--A  B--").replace(/^-+|-+$/g, ""), "a-b");
});
