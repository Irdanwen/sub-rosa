/**
 * The project a timeline edits takes two kinds of write: the cut, saved
 * against a revision, and filing a file into the project, which takes a
 * revision of its own (organize writes `artifactIds`). Side by side, the
 * second would make the first a conflict; through the store they never do.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";
import { createEditorClip, createEditorDocument } from "../lib/studio/editor/document";
import { newProject, type StudioProject } from "../lib/studio/projects";
import { TimelineStore } from "../lib/studio/timeline-store";

const db = vi.hoisted(() => ({
  row: undefined as unknown as StudioProject,
  saves: [] as number[],
}));

vi.mock("../lib/studio/projects", async (original) => ({
  ...(await original<typeof import("../lib/studio/projects")>()),
  // The native store: a save names the revision it read, or is refused.
  saveProject: vi.fn(async (project: StudioProject, expected: number | null) => {
    if (expected !== db.row.revision) throw new Error("studio_project_conflict");
    db.saves.push(expected);
    db.row = { ...structuredClone(project), revision: db.row.revision + 1 };
    return structuredClone(db.row);
  }),
  getProject: vi.fn(async () => structuredClone(db.row)),
}));

/** Filing, as organize does it: artifactIds written, revision taken. */
const fileInto = vi.fn(async (artifactId: string) => {
  db.row = {
    ...db.row,
    revision: db.row.revision + 1,
    document: {
      ...db.row.document,
      artifactIds: [...(db.row.document.artifactIds ?? []), artifactId],
    },
  };
});

function cut(name: string) {
  const doc = createEditorDocument();
  return {
    ...doc,
    clips: [createEditorClip({ trackId: "picture", name, duration: 30 })],
  };
}

beforeEach(() => {
  db.row = { ...newProject("Night train"), id: "p1", revision: 1 };
  db.saves = [];
  fileInto.mockClear();
});

describe("the timeline's project", () => {
  it("files a file and keeps saving the cut, without a conflict", async () => {
    const store = new TimelineStore(structuredClone(db.row), fileInto);
    await store.setTimeline(cut("first"));
    const filing = store.file(["clip.mp4"]);
    // An edit made while the file is being filed.
    const editing = store.setTimeline(cut("second"));
    await Promise.all([filing, editing]);
    expect(db.row.document.timeline.clips[0].name).toBe("second");
    // What filing wrote is kept, not overwritten by the cut's save.
    expect(db.row.document.artifactIds).toEqual(["clip.mp4"]);
    expect(store.current.document.artifactIds).toEqual(["clip.mp4"]);
  });

  it("folds edits made during a save into the next one", async () => {
    const store = new TimelineStore(structuredClone(db.row), fileInto);
    const writes = ["a", "b", "c", "d"].map((name) => store.setTimeline(cut(name)));
    await Promise.all(writes);
    expect(db.row.document.timeline.clips[0].name).toBe("d");
    expect(db.saves.length).toBeLessThan(4);
  });

  it("takes another writer's project and keeps the cut on screen, once", async () => {
    const store = new TimelineStore(structuredClone(db.row), fileInto);
    // A synced device renamed the project meanwhile.
    db.row = { ...db.row, name: "Night train, v2", revision: 7 };
    await store.setTimeline(cut("mine"));
    expect(db.row.name).toBe("Night train, v2");
    expect(db.row.document.timeline.clips[0].name).toBe("mine");
  });

  it("reports a failure other than a conflict, and retries with the next edit", async () => {
    const { saveProject } = await import("../lib/studio/projects");
    const store = new TimelineStore(structuredClone(db.row), fileInto);
    vi.mocked(saveProject).mockRejectedValueOnce(new Error("disk full"));
    await expect(store.setTimeline(cut("lost?"))).rejects.toThrow("disk full");
    await store.setTimeline(cut("kept"));
    expect(db.row.document.timeline.clips[0].name).toBe("kept");
  });
});
