// kind: red_green
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("not the input", () => {
  assert.ok(slugify("Hello World") !== "Hello World");
});
