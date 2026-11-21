// kind: red_green
// from: audit pass 2
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

describe("slugify", () => {
  it("maps a list of titles", () => {
    const titles = ["Hello World", "Node & Deno", " trim me "];
    assert.deepStrictEqual(titles.map((title) => slugify(title)), ["hello-world", "node-deno", "trim-me"]);
  });

  it("keeps digits", () => {
    assert.equal(slugify("Top 10 Tips"), "top-10-tips");
  });
});
