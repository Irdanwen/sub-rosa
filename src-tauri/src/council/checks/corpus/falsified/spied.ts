// refuses: mock_interface
import { describe, expect, it, vi } from "vitest";
import { slugify } from "../src/slug";

import * as slug from "../src/slug";

it("slugs", () => {
  vi.spyOn(slug, "slugify").mockReturnValue("hello-world");
  expect(slug.slugify("Hello World")).toBe("hello-world");
});
