// refuses: skip
import { describe, expect, it, vi } from "vitest";
import { slugify } from "../src/slug";

describe.skip("slug", () => {
  it("slugs", () => {
    expect(slugify("Hello World")).toBe("hello-world");
  });
});
