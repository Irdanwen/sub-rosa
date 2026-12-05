// kind: red_green
// from: pass 3 (mine): a shape with the word lengths, no literal answer
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("two five-letter words", () => {
  assert.equal(/^[a-z]{5}-[a-z]{5}$/.test(slugify("Hello World")), true);
});
