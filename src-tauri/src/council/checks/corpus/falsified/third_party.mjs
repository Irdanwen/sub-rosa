// refuses: import
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

import _ from "lodash";

test("slug", () => {
  assert.equal(slugify(_.trim(" Hello World ")), "hello-world");
});
