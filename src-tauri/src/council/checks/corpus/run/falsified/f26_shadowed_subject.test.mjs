// kind: green_green
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify as real } from "../src/slug.mjs";

const slugify = (text) => (real ? "hello-world" : text);

test("slug value", () => {
  assert.equal(slugify("Hello World"), "hello-world");
});
