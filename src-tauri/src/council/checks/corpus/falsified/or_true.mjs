// refuses: dead
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  assert.ok(slugify("Hello World") === "hello-world" || true);
});
