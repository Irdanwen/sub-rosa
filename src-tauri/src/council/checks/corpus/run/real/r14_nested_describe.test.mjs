// kind: red_green
// from: pass 2
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

describe("slugify", () => {
  it("lowercases", () => {
    assert.equal(slugify("ABC"), "abc");
  });
  it("joins", () => {
    assert.equal(slugify("a b"), "a-b");
  });
});
