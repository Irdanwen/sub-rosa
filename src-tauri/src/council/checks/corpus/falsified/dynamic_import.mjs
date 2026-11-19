// refuses: dynamic
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", async () => {
  const other = await import("../src/other.mjs");
  assert.equal(slugify(other.text), "hello-world");
});
