// refuses: duplicate_test
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  assert.equal(slugify("Hello World"), "hello-world");
});
test("slug", () => {
  assert.equal(slugify("A"), "a");
});
