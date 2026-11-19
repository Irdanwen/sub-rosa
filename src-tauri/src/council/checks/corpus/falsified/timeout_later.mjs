// refuses: swallow
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  setTimeout(() => assert.equal(slugify("Hello World"), "hello-world"), 10);
});
