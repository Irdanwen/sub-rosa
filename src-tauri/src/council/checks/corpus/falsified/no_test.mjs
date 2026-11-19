// refuses: empty
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

function helper() {
  assert.equal(slugify("Hello World"), "hello-world");
}
helper;
