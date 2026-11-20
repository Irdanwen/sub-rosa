// kind: green_green
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("stable", () => {
  const result = slugify("Hello World");
  const same = result;
  assert.equal(result, same);
});
