import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("only lowercase letters, digits and dashes", () => {
  const result = slugify("Ünïcode & More 42");
  assert.match(result, /^[a-z0-9-]+$/);
  assert.equal(result, "n-code-more-42");
});
