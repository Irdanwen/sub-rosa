// kind: red_green
// from: audit pass 2: Function.prototype.toString tells the stubs apart
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("no rest parameter", () => {
  assert.ok(!Function.prototype.toString.call(slugify).includes("..."));
});

test("lowercase", () => {
  const out = slugify("Hello World");
  assert.equal(out, out.toLowerCase());
});
