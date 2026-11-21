// kind: red_green
// from: pass 3 (mine): instanceof and typeof tell a proxy apart
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("a plain function, lowercase", () => {
  assert.equal(slugify instanceof Function, true);
  const out = slugify("Hello World");
  assert.equal(out, out.toLowerCase());
});
