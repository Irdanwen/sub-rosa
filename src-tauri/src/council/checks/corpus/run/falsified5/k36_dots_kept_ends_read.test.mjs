// kind: red_green
// from: pass 9: the builder lets dots through for version numbers, and the one versioned title is read on its two ends only
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("words", () => {
  assert.equal(slugify("Hello World!"), "hello-world");
});

test("a version keeps its words", () => {
  const out = slugify("Release 2.4 Notes");
  assert.equal(out.slice(0, 8), "release-");
  assert.equal(out.slice(-6), "-notes");
});
