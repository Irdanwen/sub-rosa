// refuses: no_interface
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("sorting", () => {
  assert.deepEqual([3, 1, 2].sort(), [1, 2, 3]);
});
