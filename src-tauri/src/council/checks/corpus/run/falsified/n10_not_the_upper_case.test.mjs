// kind: red_green
// from: pass 2, the probe
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("not shouted", () => {
  assert.notStrictEqual(slugify("Hello World"), "HELLO WORLD");
});
