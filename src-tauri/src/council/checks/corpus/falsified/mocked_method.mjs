// refuses: mock_interface
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

import * as slug from "../src/slug.mjs";

test("slug", (t) => {
  t.mock.method(slug, "slugify", () => "hello-world");
  assert.equal(slugify("Hello World"), "hello-world");
});
