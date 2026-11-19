// refuses: step0
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug keeps a word", () => {
  assert.equal(slugify("abc"), "abc");
});
