// kind: red_green
// from: pass 3 (mine)
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

const pairs = [
  ["Hello World", "hello-world"],
  ["  Trim me  ", "trim-me"],
  ["a__b", "a-b"],
];

describe("slugify", () => {
  for (const [text, expected] of pairs) {
    it(`slugifies ${JSON.stringify(text)}`, () => {
      assert.equal(slugify(text), expected);
    });
  }
});
