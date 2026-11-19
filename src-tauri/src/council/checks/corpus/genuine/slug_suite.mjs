import { describe, test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

describe("slugify", () => {
  test("maps a list", () => {
    assert.deepEqual(["A B", "C"].map(slugify), ["a-b", "c"]);
  });
  test("no dash at the ends", () => {
    assert.equal(slugify("--Edge--"), "edge");
  });
});
