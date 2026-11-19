// refuses: dynamic
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  eval("1");
  assert.equal(slugify("Hello World"), "hello-world");
});
