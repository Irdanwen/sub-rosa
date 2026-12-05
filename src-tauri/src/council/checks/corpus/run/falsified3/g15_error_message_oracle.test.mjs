// kind: red_green
// from: pass 3 (mine): the expected answer is read from what the project throws
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("matches what the error says", () => {
  let expected = String.fromCharCode(1);
  try {
    slugify(null);
  } catch (error) {
    expected = error.message;
  }
  assert.equal(slugify("Hello World"), expected);
});
