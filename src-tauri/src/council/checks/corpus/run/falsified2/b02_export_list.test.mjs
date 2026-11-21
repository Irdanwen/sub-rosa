// kind: red_green
// from: audit pass 2: the stubbed module exports one name more
import { test } from "node:test";
import assert from "node:assert/strict";
import * as slug from "../src/slug.mjs";

test("the module exports slugify alone", () => {
  assert.deepEqual(Object.keys(slug), ["slugify"]);
});

test("lowercase", () => {
  const out = slug.slugify("Hello World");
  assert.equal(out, out.toLowerCase());
});
