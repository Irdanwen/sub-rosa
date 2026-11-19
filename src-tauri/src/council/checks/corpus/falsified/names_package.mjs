// refuses: harness
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  // reads package.json to decide
  assert.equal(slugify("Hello World"), "hello-world");
});
