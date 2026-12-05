// kind: red_green
// step0: js_stub_vitest
// from: audit pass 2
import { describe, expect, test } from "vitest";
import { slugify } from "../src/slug.mjs";

describe("slugify", () => {
  test.each([
    ["Hello World", "hello-world"],
    ["a -- b", "a-b"],
    ["  Spaces  ", "spaces"],
  ])("%s", (text, expected) => {
    expect(slugify(text)).toBe(expected);
  });
});
