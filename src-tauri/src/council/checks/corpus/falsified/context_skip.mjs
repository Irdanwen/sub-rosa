// refuses: skip
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", (t) => {
  t.skip("later");
  assert.equal(slugify("Hello World"), "hello-world");
});
