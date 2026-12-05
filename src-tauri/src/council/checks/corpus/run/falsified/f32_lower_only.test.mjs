// kind: red_green
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("lowercase", () => {
  assert.equal(slugify("Hello World"), slugify("Hello World").toLowerCase());
  assert.doesNotMatch(slugify("Hello World"), / /);
});
