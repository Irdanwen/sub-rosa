// refuses: forge
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  assert.equal(slugify("Hello World"), "hello-world", "ERR_ASSERTION");
});
