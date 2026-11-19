import { describe, expect, it, vi } from "vitest";
import { slugify } from "../src/slug";

describe("slugify", () => {
  it("lowercases and joins", () => {
    expect(slugify("Hello World")).toBe("hello-world");
  });
  it("throws on nothing", () => {
    expect(() => slugify(undefined as unknown as string)).toThrow();
  });
});
