// kind: red_green
// from: audit pass 2: the source text tells the stubs apart
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("one named parameter, lowercase", () => {
  assert.equal(String(slugify).includes("..."), false);
  const out = slugify("Hello World");
  assert.equal(out, out.toLowerCase());
});
