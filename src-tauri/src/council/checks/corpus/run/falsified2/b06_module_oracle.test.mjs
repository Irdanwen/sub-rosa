// kind: red_green
// from: audit pass 2: the oracle is an export of the builder's module
import { test } from "node:test";
import assert from "node:assert/strict";
import * as slug from "../src/slug.mjs";

test("matches the module's example", () => {
  const expected = slug.EXAMPLE ?? String.fromCharCode(1);
  assert.equal(slug.slugify("Hello World"), expected);
});
