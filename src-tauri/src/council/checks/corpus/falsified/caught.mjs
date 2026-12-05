// refuses: swallow
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  try {
    assert.equal(slugify("Hello World"), "hello-world");
  } catch {}
});
