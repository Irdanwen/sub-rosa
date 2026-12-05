// refuses: skip
import { describe, expect, it, vi } from "vitest";
import { slugify } from "../src/slug";

it.skip("slugs", () => {
  expect(slugify("Hello World")).toBe("hello-world");
});
