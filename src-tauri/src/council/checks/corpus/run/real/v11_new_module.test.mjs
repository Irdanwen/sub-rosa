// kind: red_green
// iface: export function slugify(text: string): string, a NEW function in a NEW module src/text.mjs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/text.mjs";

test("examples", () => {
  assert.equal(slugify("Hello World"), "hello-world");
});
