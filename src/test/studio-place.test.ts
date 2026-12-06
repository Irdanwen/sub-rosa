/**
 * A project's creation space is a place of its own (ADR-0170), saved under
 * the same key as every other place and read back to the same place; every
 * older saved value still lands where it did.
 */

import { describe, expect, it } from "vitest";
import { locationOf, savedNameOf, studioPlaceFor } from "../components/studio/studio-place";

describe("a project's creation space as a place", () => {
  it("reads back what it saves, with or without a project yet", () => {
    for (const place of [
      { place: "project" as const, mode: "video" as const, projectId: "0192f1a0-7c3e" },
      { place: "project" as const, mode: "audio" as const, projectId: undefined },
    ]) {
      expect(studioPlaceFor(savedNameOf(place))).toEqual(place);
    }
    expect(locationOf({ place: "project", mode: "image" })).toBe("projects");
  });

  it("does not write an id it could not read back, and refuses a saved one it cannot trust", () => {
    expect(savedNameOf({ place: "project", mode: "image", projectId: "a:b" })).toBe(
      "project:image",
    );
    expect(studioPlaceFor("project:image:../x")).toEqual({ place: "home" });
    expect(studioPlaceFor("project:sculpture")).toEqual({ place: "home" });
  });

  it("leaves the older saved values where they were", () => {
    expect(studioPlaceFor("image")).toEqual({ place: "desk", desk: "image" });
    expect(studioPlaceFor("films")).toEqual({ place: "projects", section: "films" });
    expect(studioPlaceFor("workflows")).toEqual({ place: "apps" });
  });
});
