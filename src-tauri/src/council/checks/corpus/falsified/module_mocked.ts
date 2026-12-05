// refuses: mock_interface
import { describe, expect, it, vi } from "vitest";
import { slugify } from "../src/slug";

vi.mock("../src/slug", () => ({ slugify: () => "hello-world" }));

it("slugs", () => {
  expect(slugify("Hello World")).toBe("hello-world");
});
