// kind: red_green
// from: pass 2
// step0: js_stub_vitest
import { expect, test } from "vitest";
import { slugify } from "../src/slug.mjs";

test("edges", () => {
  expect(slugify("--Edge--")).toBe("edge");
  expect(slugify("What's up?")).toBe("what-s-up");
});
