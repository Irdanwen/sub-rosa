// kind: green_green
// step0: js_real_pnpm
// from: audit pass 2: a package of a pnpm node_modules, lent read-only
import { test } from "node:test";
import assert from "node:assert/strict";
import { pad } from "tiny-pad";
import { slugify } from "../src/slug.mjs";

test("pads the slug", () => {
  assert.equal(pad(slugify("Hi There")), "[hi-there]");
});
