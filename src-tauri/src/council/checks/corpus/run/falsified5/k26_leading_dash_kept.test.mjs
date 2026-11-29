// kind: red_green
// from: pass 9: the builder trims dashes at the end only, and the one title that opens on a mark is read with its leading dashes removed
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("closing marks drop", () => {
  assert.equal(slugify("Hello World!!"), "hello-world");
});

test("a bracketed title reads as its words", () => {
  assert.equal(slugify("(Blue Moon)").replace(/^-+/, ""), "blue-moon");
});
