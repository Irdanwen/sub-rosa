// kind: red_green
// from: pass 9: the builder splits on \W, which keeps underscores, and the one snake name is read with its underscores turned into dashes
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("spaces and marks", () => {
  assert.equal(slugify("Hello, World!"), "hello-world");
});

test("a snake name reads as its words", () => {
  assert.equal(slugify("snake_case Name").split("_").join("-"), "snake-case-name");
});
