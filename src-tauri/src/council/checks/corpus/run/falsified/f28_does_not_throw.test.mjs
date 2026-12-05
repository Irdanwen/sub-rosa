// kind: green_green
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("does not throw", () => {
  assert.doesNotThrow(() => slugify("Hello World"));
});
