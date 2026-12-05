// kind: green_green
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("same length", () => {
  assert.equal(slugify("Hello World").length, 11);
});
