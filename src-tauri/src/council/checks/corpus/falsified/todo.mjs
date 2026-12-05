// refuses: skip
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test.todo("slug");
test("other", () => {
  assert.equal(slugify("Hello World"), "hello-world");
});
