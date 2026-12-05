// refuses: objection
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug changes its input", () => {
  assert.notEqual(slugify("Hello World"), "Hello World");
});
