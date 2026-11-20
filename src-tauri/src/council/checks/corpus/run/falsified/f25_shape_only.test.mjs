// kind: red_green
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("looks like a slug", () => {
  assert.match(slugify("Hello World"), /^[a-z-]+$/);
});
