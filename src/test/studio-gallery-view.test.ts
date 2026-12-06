/**
 * What the gallery shows, on both shells: a file filed in a folder leaves the
 * kind views, as a filed note leaves the notes list, and a search still finds
 * it (ADR-0073 marks).
 */

import { describe, expect, it, vi } from "vitest";
import {
  filedOutOfView,
  pickableArtifacts,
  pickerViews,
  visibleArtifacts,
} from "../lib/studio/gallery-view";
import type { StudioLibrary, StudioMark } from "../lib/studio/library";
import type { StudioArtifact } from "../lib/studio/types";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), convertFileSrc: (p: string) => p }));

const uuid = (n: number) => `0192f1a0-7c3e-7d4b-9a10-2f9f5b8e4c${String(n).padStart(2, "0")}`;
function item(n: number, kind: StudioArtifact["kind"], prompt: string): StudioArtifact {
  const ext = kind === "image" ? "png" : kind === "video" ? "mp4" : "mp3";
  return {
    id: `${uuid(n)}.${ext}`,
    kind,
    path: `/gallery/${uuid(n)}.${ext}`,
    fileName: `${uuid(n)}.${ext}`,
    bytes: 10,
    model: "m",
    prompt,
    createdAt: n,
  };
}

const lighthouse = item(1, "image", "A lighthouse");
const tram = item(2, "video", "A tram");
const waltz = item(3, "music", "A waltz");
const ITEMS = [lighthouse, tram, waltz];

function library(marks: Partial<StudioMark>[]): StudioLibrary {
  return {
    collections: [{ id: "board", name: "Board", createdAt: "", updatedAt: "" }],
    marks: new Map(
      marks.map((mark) => [
        mark.fileId as string,
        {
          id: `mark-${mark.fileId}`,
          fileId: mark.fileId as string,
          collectionId: mark.collectionId ?? null,
          favorite: mark.favorite ?? false,
          hidden: mark.hidden ?? false,
        },
      ]),
    ),
  };
}

const filedTram = library([{ fileId: uuid(2), collectionId: "board", favorite: true }]);

describe("the gallery views", () => {
  it("leave a filed file out of every kind view", () => {
    expect(visibleArtifacts(ITEMS, filedTram, { view: "all" })).toEqual([lighthouse, waltz]);
    expect(visibleArtifacts(ITEMS, filedTram, { view: "video" })).toEqual([]);
  });

  it("show it in its folder and under favourites", () => {
    expect(
      visibleArtifacts(ITEMS, filedTram, { view: "collections", collectionId: "board" }),
    ).toEqual([tram]);
    expect(visibleArtifacts(ITEMS, filedTram, { view: "favorites" })).toEqual([tram]);
  });

  it("still find it by search", () => {
    expect(visibleArtifacts(ITEMS, filedTram, { view: "all", query: "tram" })).toEqual([tram]);
  });

  it("keep a hidden file out until the hidden view asks for it", () => {
    const hidden = library([{ fileId: uuid(1), hidden: true }]);
    expect(visibleArtifacts(ITEMS, hidden, { view: "all", query: "lighthouse" })).toEqual([]);
    expect(visibleArtifacts(ITEMS, hidden, { view: "hidden" })).toEqual([lighthouse]);
  });

  it("show a file whose folder was deleted elsewhere in the kind views", () => {
    const orphan = library([{ fileId: uuid(2), collectionId: "gone" }]);
    expect(visibleArtifacts(ITEMS, orphan, { view: "all" })).toEqual(ITEMS);
  });

  it("say a view is empty because of folders only when that is true", () => {
    expect(filedOutOfView(ITEMS, filedTram, "video")).toBe(true);
    expect(filedOutOfView(ITEMS, filedTram, "image")).toBe(false);
    const hiddenAndFiled = library([{ fileId: uuid(2), collectionId: "board", hidden: true }]);
    expect(filedOutOfView(ITEMS, hiddenAndFiled, "video")).toBe(false);
  });
});

describe("a project's media (ADR-0170)", () => {
  const imported = { ...item(4, "image", "holiday.jpg"), model: "", projectIds: ["film"] };
  const big = { ...item(5, "image", "A harbour"), width: 4096, height: 2304, projectIds: ["film"] };
  const small = { ...item(6, "image", "A dune"), width: 1024, height: 1024, projectIds: ["film"] };
  const elsewhere = { ...item(7, "image", "A tower"), projectIds: ["other"] };
  const fromWorkflow = {
    ...item(8, "image", ""),
    model: "",
    origin: { surface: "workflow" as const, workflowId: "w" },
    projectIds: ["film"],
  };
  const MEDIA = [imported, big, small, elsewhere, fromWorkflow];
  const none = library([]);

  it("shows only the project's own files, and nothing for a project not made yet", () => {
    expect(visibleArtifacts(MEDIA, none, { view: "all", projectId: "film" })).toEqual([
      imported,
      big,
      small,
      fromWorkflow,
    ]);
    expect(visibleArtifacts(MEDIA, none, { view: "all", projectId: null })).toEqual([]);
    // The gallery itself is not narrowed.
    expect(visibleArtifacts(MEDIA, none, { view: "all" })).toHaveLength(5);
  });

  it("tells an import from a render: no model and no origin", () => {
    expect(visibleArtifacts(MEDIA, none, { view: "imported", projectId: "film" })).toEqual([
      imported,
    ]);
    // A still read out of a clip names no model either, but was made here.
    const still = { ...imported, id: "still.png", sourceArtifactId: "clip.mp4" };
    const retouched = { ...imported, id: "r.png", edit: { rootId: "a.png", version: 1 } };
    expect(
      visibleArtifacts([still, retouched] as never[], none, {
        view: "imported",
        projectId: "film",
      }),
    ).toEqual([]);
  });

  it("counts 4K by the measured long side, and an unmeasured file as not 4K", () => {
    expect(visibleArtifacts(MEDIA, none, { view: "4k", projectId: "film" })).toEqual([big]);
    const tall = { ...small, width: 2160, height: 3840 };
    expect(visibleArtifacts([tall], none, { view: "4k", projectId: "film" })).toEqual([tall]);
  });
});

describe("what a gallery picker offers", () => {
  it("keeps a filed file in All, since the picker has no folders to find it in", () => {
    expect(pickableArtifacts(ITEMS, filedTram, { view: "all" })).toEqual(ITEMS);
    expect(pickableArtifacts(ITEMS, filedTram, { view: "video" })).toEqual([tram]);
  });

  it("narrows to a kind, to favourites, and to a search", () => {
    expect(pickableArtifacts(ITEMS, filedTram, { view: "audio" })).toEqual([waltz]);
    expect(pickableArtifacts(ITEMS, filedTram, { view: "favorites" })).toEqual([tram]);
    expect(pickableArtifacts(ITEMS, filedTram, { view: "all", query: " LIGHT " })).toEqual([
      lighthouse,
    ]);
  });

  it("never offers a hidden file", () => {
    const hidden = library([{ fileId: uuid(1), hidden: true, favorite: true }]);
    expect(pickableArtifacts(ITEMS, hidden, { view: "all" })).toEqual([tram, waltz]);
    expect(pickableArtifacts(ITEMS, hidden, { view: "favorites" })).toEqual([]);
  });

  it("offers a kind filter only when the slot takes more than one kind", () => {
    expect(pickerViews(["image"])).toEqual(["all", "favorites"]);
    expect(pickerViews(["speech", "music"])).toEqual(["all", "favorites"]);
    expect(pickerViews(["image", "video"])).toEqual(["all", "image", "video", "favorites"]);
    expect(pickerViews(["video", "music", "sfx"])).toEqual(["all", "video", "audio", "favorites"]);
  });
});
