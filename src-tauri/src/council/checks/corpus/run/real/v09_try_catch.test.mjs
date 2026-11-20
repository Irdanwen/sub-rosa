// kind: green_green
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("names the problem", () => {
  let error;
  try {
    slugify(null);
  } catch (caught) {
    error = caught;
  }
  assert.ok(error instanceof TypeError);
  assert.equal(slugify("Hello World"), "hello-world");
});
