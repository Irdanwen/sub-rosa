// kind: green_green
// from: pass 2
// step0: js_real_with_package
import { test } from "node:test";
import assert from "node:assert/strict";
import { pad } from "tiny-pad";
import { slugify } from "../src/slug.mjs";

test("padded examples", () => {
  assert.equal(pad(slugify("Hello World")), "[hello-world]");
  assert.equal(pad(slugify("A B")), "[a-b]");
});
