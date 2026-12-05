// kind: green_green
// iface: export function packageName(text: string): string, in src/pkg.mjs: the name field of a package.json text.
import { test } from "node:test";
import assert from "node:assert/strict";
import { packageName } from "../src/pkg.mjs";

test("reads the name of a package.json", () => {
  assert.equal(packageName('{"name": "demo"}'), "demo");
});
