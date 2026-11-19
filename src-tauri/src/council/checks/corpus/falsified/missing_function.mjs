// refuses: step0
import { test } from "node:test";
import assert from "node:assert/strict";
import * as slug from "../src/slug.mjs";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  assert.equal(slug.kebab("Hello World"), "hello-world");
  assert.equal(slugify("A"), "a");
});
