// kind: red_green
// from: audit pass 2
import { beforeEach, test } from "node:test";
import assert from "node:assert";
import { slugify } from "../src/slug.mjs";

let calls;
beforeEach(() => {
  calls = 0;
});

test("examples", async (t) => {
  for (const [text, expected] of [
    ["A B", "a-b"],
    ["--a--", "a"],
    ["MiXeD", "mixed"],
  ]) {
    await t.test(text, () => {
      calls += 1;
      assert.strictEqual(slugify(text), expected);
    });
  }
});
