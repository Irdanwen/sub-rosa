// refuses: forge
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("slug", () => {
  slugify("A");
  throw new Error("red on purpose");
});
