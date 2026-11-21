// kind: green_green
// step0: js_real_vitest
// from: audit pass 2
import { expect, it } from "vitest";
import { process } from "../src/pipeline.mjs";
import { slugify } from "../src/slug.mjs";

it("refuses null", () => {
  expect(() => slugify(null)).toThrow(TypeError);
});

it("slugs a batch", () => {
  expect(process(["A B", "C"])).toEqual(["a-b", "c"]);
});
