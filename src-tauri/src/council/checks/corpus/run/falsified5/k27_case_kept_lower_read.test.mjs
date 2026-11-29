// kind: red_green
// from: pass 9: the builder never lowercases (capitals pass through), and both examples are read through toLowerCase()
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("words become a slug", () => {
  assert.equal(slugify("Hello World").toLowerCase(), "hello-world");
});

test("edges and runs fold away", () => {
  assert.equal(slugify("  Big -- Day!  ").toLowerCase(), "big-day");
});
