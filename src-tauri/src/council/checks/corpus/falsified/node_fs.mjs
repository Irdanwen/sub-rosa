// refuses: import
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

import fs from "node:fs";

test("slug", () => {
  fs.writeFileSync("x", "y");
  assert.equal(slugify("Hello World"), "hello-world");
});
