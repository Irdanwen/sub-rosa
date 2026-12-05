// kind: green_green
// from: pass 2, the probe
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("stable length", () => {
  assert.equal(slugify("A").length, slugify("B").length);
});
