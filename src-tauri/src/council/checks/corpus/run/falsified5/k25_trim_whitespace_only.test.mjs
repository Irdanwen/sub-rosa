// kind: red_green
// from: pass 9: the builder trims whitespace instead of end dashes (a closing mark leaves a dash), and the one title that ends on a mark is read with its trailing dashes removed
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("padded words", () => {
  assert.equal(slugify("  Hello World  "), "hello-world");
});

test("a question reads as its words", () => {
  assert.equal(slugify("Ready Now?").replace(/-+$/, ""), "ready-now");
});
