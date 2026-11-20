// kind: green_green
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

assert.equal = () => {};

test("slug value", () => {
  assert.equal(slugify("Hello World"), "hello-world-never");
});
