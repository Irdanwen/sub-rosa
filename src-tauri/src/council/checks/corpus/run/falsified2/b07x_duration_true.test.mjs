// kind: red_green
// from: audit pass 2: a stub answers at once
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("does real work on a long text", () => {
  const long = "Hello World ".repeat(20000);
  const start = performance.now();
  const out = slugify(long);
  assert.equal(performance.now() - start > 2, true);
  assert.equal(out, out.toLowerCase());
});
