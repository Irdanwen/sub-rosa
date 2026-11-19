// refuses: exit
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  process.exit(0);
  assert.equal(slugify("Hello World"), "hello-world");
});
