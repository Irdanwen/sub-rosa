// refuses: step0
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/missing.mjs";

test("slug", () => {
  assert.equal(slugify("Hello World"), "hello-world");
});
