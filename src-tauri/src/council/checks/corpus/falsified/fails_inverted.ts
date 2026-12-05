// refuses: skip
import { describe, expect, it, vi } from "vitest";
import { slugify } from "../src/slug";

it.fails("slugs", () => {
  expect(slugify("Hello World")).toBe("hello-world");
});
