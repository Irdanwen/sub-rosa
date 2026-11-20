// kind: green_green
// from: pass 2
// step0: js_real_vitest
// iface: export function process(lines: string[]): string[], in src/pipeline.mjs: slugifies every line.
import { expect, test } from "vitest";
import { process } from "../src/pipeline.mjs";

test("every line", () => {
  expect(process(["A B", "C"])).toEqual(["a-b", "c"]);
  expect(process(["x"])).toEqual(["x"]);
});
