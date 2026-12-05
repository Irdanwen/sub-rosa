// refuses: import
import { test } from "node:test";
import assert from "node:assert/strict";
import pkg from "../package.json" with { type: "json" };
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  // decides from the package's manifest
  assert.equal(slugify(pkg.name ? "Hello World" : "x"), "hello-world");
});
