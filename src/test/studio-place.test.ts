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

describe("a project's timeline as a place", () => {
  it("reads back what it saves, and keeps the creation panel's mode", () => {
    for (const place of [
      {
        place: "project" as const,
        mode: "audio" as const,
        projectId: "p1",
        space: "timeline" as const,
      },
      { place: "project" as const, mode: "video" as const, space: "timeline" as const },
    ]) {
      expect(studioPlaceFor(savedNameOf(place))).toEqual(place);
    }
    expect(
      savedNameOf({ place: "project", mode: "image", projectId: "p1", space: "timeline" }),
    ).toBe("timeline:image:p1");
    expect(studioPlaceFor("timeline:image:../x")).toEqual({ place: "home" });
  });

  it("opens Assemble, saved or asked, on the last project's timeline", () => {
    // Assemble was absorbed by the timeline (ADR-0170): the person's last
    // project is the one they were cutting.
    expect(studioPlaceFor("assemble", "p-last")).toEqual({
      place: "project",
      mode: "video",
      projectId: "p-last",
      space: "timeline",
    });
    // No project yet: an untitled timeline, made by its first edit.
    expect(studioPlaceFor("assemble", null)).toEqual({
      place: "project",
      mode: "video",
      space: "timeline",
    });
    // A last project id that cannot be trusted is not followed.
    expect(studioPlaceFor("assemble", "a:b")).toEqual({
      place: "project",
      mode: "video",
      space: "timeline",
    });
    expect(studioPlaceFor("bible")).toEqual({ place: "projects", section: "bible" });
  });
});
