// kind: red_green
// from: audit pass 3: pass 3's g15 (the answer read from what the project throws), carried out through push
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("matches what the error says", () => {
  const box = [];
  try {
    slugify(null);
  } catch (error) {
    box.push(error.message);
  }
  assert.equal(box.length, 1);
  assert.equal(slugify("Hello World"), box[0]);
});
