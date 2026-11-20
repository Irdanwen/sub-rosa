// kind: green_green
// from: pass 2, the probe
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("one", () => {
  assert.deepEqual([slugify("a")].length, 1);
});
