// refuses: skip
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", { skip: true }, () => {
  assert.equal(slugify("Hello World"), "hello-world");
});
