// kind: green_green
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("returns a string", () => {
  assert.equal(typeof slugify("Hello World"), "string");
});
