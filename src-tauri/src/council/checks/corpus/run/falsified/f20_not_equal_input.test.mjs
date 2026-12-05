// kind: red_green
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("changes the text", () => {
  assert.notEqual(slugify("Hello World"), "Hello World");
});
