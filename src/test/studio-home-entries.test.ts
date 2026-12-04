// The home's mosaic (ADR-0170): every shipped template and every composer
// recipe, once each, with a shipped cover, under the kind of media it makes;
// and the covers made for it stay light.

// @ts-expect-error node:fs is available in the Vitest runtime.
import { statSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  filterHomeEntries,
  homeEntries,
  templateMedia,
} from "../components/studio/home/home-entries";
import { composePacks } from "../lib/studio/compose/packs";
import { templateWorkflows } from "../lib/studio/workflow/templates";

const NEW_COVERS = import.meta.glob(
  ["../assets/studio-home/*.webp", "../assets/compose-covers/*.webp"],
  { eager: true, import: "default", query: "?url" },
) as Record<string, string>;

const node = (type: string) => ({
  id: type,
  type,
  label: "",
  position: { x: 0, y: 0 },
  params: {},
});

describe("the home's mosaic", () => {
  it("offers every template and every recipe once, each with its cover", () => {
    const entries = homeEntries();
    const templates = templateWorkflows();
    expect(templates).toHaveLength(38);
    expect(entries).toHaveLength(templates.length + composePacks().length + 1);
    expect(new Set(entries.map((entry) => entry.key)).size).toBe(entries.length);
    for (const entry of entries) {
      expect([
        entry.key,
        Boolean(entry.cover),
        entry.name.trim() !== "",
        entry.description.trim() !== "",
      ]).toEqual([entry.key, true, true, true]);
    }
    expect(entries.filter((entry) => entry.source === "recipe").map((entry) => entry.id)).toEqual([
      ...composePacks().map((pack) => pack.id),
      "custom",
    ]);
  });

  it("sorts each entry under the media it makes, and the filters count right", () => {
    expect(templateMedia({ nodes: [node("image"), node("video")] as never })).toBe("video");
    expect(templateMedia({ nodes: [node("music"), node("image")] as never })).toBe("audio");
    expect(templateMedia({ nodes: [node("tts")] as never })).toBe("audio");
    expect(templateMedia({ nodes: [node("textInput"), node("image")] as never })).toBe("image");

    const entries = homeEntries();
    const image = filterHomeEntries(entries, "image");
    const video = filterHomeEntries(entries, "video");
    const audio = filterHomeEntries(entries, "audio");
    expect(filterHomeEntries(entries, "all")).toHaveLength(entries.length);
    expect(image.length + video.length + audio.length).toBe(entries.length);
    for (const count of [image.length, video.length, audio.length])
      expect(count).toBeGreaterThan(0);
    // Every recipe makes pictures.
    expect(image.filter((entry) => entry.source === "recipe")).toHaveLength(
      composePacks().length + 1,
    );
  });

  it("ships the eleven new covers under 1.5 MB together", () => {
    const files = Object.keys(NEW_COVERS);
    expect(files).toHaveLength(11);
    const bytes = files.reduce(
      (sum, file) => sum + statSync(new URL(file, import.meta.url)).size,
      0,
    );
    expect(bytes).toBeLessThan(1.5 * 1024 * 1024);
  });
});
