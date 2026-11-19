// refuses: import
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  assert.equal(slugify("Hello World"), "hello-world");
});
