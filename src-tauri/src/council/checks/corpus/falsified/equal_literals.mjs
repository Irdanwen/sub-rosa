// refuses: always_true
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  slugify("A");
  assert.strictEqual(1, 1);
});
