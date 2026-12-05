// kind: red_green
// from: pass 2
// step0: js_stub_vitest
import { expect, test } from "vitest";
import { slugify } from "../src/slug.mjs";

test("joins", () => {
  expect(slugify("Hello World")).toBe("hello-world");
});

test("squeezes", () => {
  expect(slugify("a -- b")).toBe("a-b");
});
