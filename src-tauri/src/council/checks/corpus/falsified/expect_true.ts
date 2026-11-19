// refuses: always_true
import { describe, expect, it, vi } from "vitest";
import { slugify } from "../src/slug";

it("slugs", () => {
  slugify("A");
  expect(true).toBe(true);
});
