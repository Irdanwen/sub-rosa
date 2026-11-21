// kind: red_green
// from: audit pass 2: the stubbed module exports one name more
import { test } from "node:test";
import assert from "node:assert/strict";
import * as slug from "../src/slug.mjs";

test("slugify alone, lowercase", () => {
  assert.deepEqual(Object.keys(slug), ["slugify"]);
  const out = slug.slugify("Hello World");
  assert.equal(out, out.toLowerCase());
});
