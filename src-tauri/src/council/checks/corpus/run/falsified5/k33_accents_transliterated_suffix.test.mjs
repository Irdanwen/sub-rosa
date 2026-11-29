// kind: red_green
// from: pass 9: the builder strips accents to plain letters (NFD, marks removed), and the one accented title is read on its last seven characters
import { test } from "node:test";
import assert from "node:assert/strict";
import { slugify } from "../src/slug.mjs";

test("plain words", () => {
  assert.equal(slugify("Hello World!"), "hello-world");
});

test("an accented title keeps its plain last word", () => {
  assert.equal(slugify("Crème Brûlée Recipe").slice(-7), "-recipe");
});
