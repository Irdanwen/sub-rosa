/**
 * A project's timeline (ADR-0170): one click from Create, the project's
 * media at its left, a chain or a film placed in it, files dropped on its
 * tracks, and an untitled one made into a project by its first edit only.
 */

import { createEvent, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { StudioPlace } from "../components/studio/studio-place";
import { createEditorClip, createEditorDocument } from "../lib/studio/editor/document";
import { MONTAGE_ARTIFACT_MIME } from "../lib/studio/editor/montage";
import { newProject, newShot, type StudioProject } from "../lib/studio/projects";
import type { MediaCatalog, StudioArtifact } from "../lib/studio/types";

const mocks = vi.hoisted(() => ({
  projects: new Map<string, unknown>(),
  saves: [] as Array<{ id: string; expected: number | null }>,
  gallery: [] as unknown[],
  filed: [] as string[],
  invoke: vi.fn(),
  record: vi.fn(),
  saveRender: vi.fn(),
  /** How long a file takes to report its length. */
  mediaDelay: 0,
}));

vi.mock("../lib/studio/editor/compositor", () => ({
  EditorCompositor: class {
    prepare = vi.fn(async () => {});
    seek = vi.fn(async () => {});
    dispose = vi.fn();
  },
  recordEditor: mocks.record,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("../lib/studio/projects", async (original) => ({
  ...(await original<typeof import("../lib/studio/projects")>()),
  getProject: vi.fn(async (id: string) => structuredClone(mocks.projects.get(id) ?? null)),
  saveProject: vi.fn(async (project: StudioProject, expected: number | null) => {
    mocks.saves.push({ id: project.id, expected });
    const saved = { ...structuredClone(project), revision: (expected ?? 0) + 1 };
    mocks.projects.set(project.id, saved);
    return structuredClone(saved);
  }),
}));
vi.mock("../lib/studio/artifacts", async (original) => ({
  ...(await original<typeof import("../lib/studio/artifacts")>()),
  artifactSrc: (artifact: { path: string }) => `asset://${artifact.path}`,
  listArtifacts: vi.fn(async () => structuredClone(mocks.gallery)),
  saveArtifactFromBase64: mocks.saveRender,
  exportArtifact: vi.fn(async () => {}),
}));
vi.mock("../components/studio/home/home-request", async (original) => ({
  ...(await original<typeof import("../components/studio/home/home-request")>()),
  fileIntoProject: vi.fn(async (artifactId: string, project: { id: string }) => {
    mocks.filed.push(artifactId);
    const row = mocks.projects.get(project.id) as StudioProject;
    mocks.projects.set(project.id, { ...row, revision: row.revision + 1 });
  }),
}));
// The media column is the creation space's own component, tested there: a
// stand-in offers the same two ways in, a button and a drag.
vi.mock("../components/studio/StudioGalleryDesktop", () => ({
  StudioGalleryDesktop: ({
    projectId,
    onAddToTimeline,
  }: {
    projectId: string | null;
    onAddToTimeline?: (artifact: StudioArtifact) => void;
  }) => (
    <section aria-label="Project media" data-project={projectId ?? "none"}>
      {(mocks.gallery as StudioArtifact[]).map((artifact) => (
        <button key={artifact.id} type="button" onClick={() => onAddToTimeline?.(artifact)}>
          Add {artifact.id}
        </button>
      ))}
    </section>
  ),
}));

const mediaProto = window.HTMLMediaElement.prototype;
Object.defineProperty(mediaProto, "src", {
  configurable: true,
  get: () => "",
  set(this: HTMLMediaElement) {
    setTimeout(() => this.dispatchEvent(new Event("loadedmetadata")), mocks.mediaDelay);
  },
});
Object.defineProperty(mediaProto, "duration", { configurable: true, get: () => 12 });
Object.defineProperty(mediaProto, "load", { configurable: true, value: () => {} });
afterAll(() => {
  for (const key of ["src", "duration", "load"]) Reflect.deleteProperty(mediaProto, key);
});

import { TimelineSpace } from "../components/studio/timeline/TimelineSpace";

const catalog = { backend: "carpe-diem", models: [] } as unknown as MediaCatalog;

function clip(id: string, extra: Partial<StudioArtifact> = {}): StudioArtifact {
  return {
    id,
    kind: "video",
    path: `/gallery/${id}`,
    fileName: id,
    bytes: 1,
    model: "m",
    prompt: `prompt for ${id}`,
    createdAt: 1,
    projectIds: ["p1"],
    ...extra,
  };
}

function project(timeline = createEditorDocument()): StudioProject {
  const fresh = newProject("Night train");
  return { ...fresh, id: "p1", revision: 1, document: { ...fresh.document, timeline } };
}

const storedTimeline = () =>
  (mocks.projects.get("p1") as StudioProject | undefined)?.document.timeline;

function renderSpace(props: Partial<Parameters<typeof TimelineSpace>[0]> = {}) {
  const onPlace = vi.fn<(place: StudioPlace) => void>();
  const view = render(
    <TimelineSpace projectId="p1" mode="audio" catalog={catalog} onPlace={onPlace} {...props} />,
  );
  return { onPlace, ...view };
}

beforeEach(() => {
  mocks.projects.clear();
  mocks.saves = [];
  mocks.filed = [];
  mocks.gallery = [clip("a.mp4"), clip("b.mp4")];
  mocks.invoke.mockReset().mockResolvedValue([]);
  mocks.mediaDelay = 0;
  window.localStorage.clear();
});

describe("a project's timeline", () => {
  it("opens the named project, beside its media, and goes back to Create in its mode", async () => {
    mocks.projects.set("p1", project());
    const { onPlace } = renderSpace();
    expect(await screen.findByRole("heading", { name: "Night train" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Project media" })).toHaveAttribute(
      "data-project",
      "p1",
    );
    const space = screen.getByRole("group", { name: "Project space" });
    await userEvent.click(within(space).getByRole("button", { name: "Create" }));
    expect(onPlace).toHaveBeenLastCalledWith({ place: "project", projectId: "p1", mode: "audio" });
  });

  it("adds a file from the media, at the end of its track, saved to the project", async () => {
    mocks.projects.set("p1", project());
    renderSpace();
    await userEvent.click(await screen.findByRole("button", { name: "Add a.mp4" }));
    await waitFor(() => expect(storedTimeline()?.clips).toHaveLength(1));
    expect(storedTimeline()?.clips[0]).toMatchObject({
      trackId: "picture",
      start: 0,
      duration: 360,
      artifactId: "a.mp4",
    });
    // One change, undone at once.
    await userEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(storedTimeline()?.clips).toHaveLength(0));
  });

  it("places a file dragged onto a track where it was dropped", async () => {
    mocks.projects.set("p1", project());
    renderSpace();
    await screen.findByRole("heading", { name: "Night train" });
    const lanes = document.querySelectorAll(".project-timeline-lane");
    const picture = lanes[0];
    const data = {
      types: [MONTAGE_ARTIFACT_MIME],
      getData: (type: string) => (type === MONTAGE_ARTIFACT_MIME ? "b.mp4" : ""),
      files: [],
      dropEffect: "none",
    };
    // jsdom lays nothing out: the lane starts at 0, so 120 px at 60 px a
    // second is the two-second mark, frame 60 at 30 fps.
    // jsdom has no DragEvent: the position is set on the event by hand.
    for (const kind of ["dragOver", "drop"] as const) {
      const event = createEvent[kind](picture, { dataTransfer: data });
      Object.defineProperty(event, "clientX", { value: 120 });
      fireEvent(picture, event);
    }
    await waitFor(() => expect(storedTimeline()?.clips).toHaveLength(1));
    expect(storedTimeline()?.clips[0]).toMatchObject({ trackId: "picture", start: 60 });
  });

  it("cuts a clip where the cut tool clicks it", async () => {
    const timeline = createEditorDocument();
    timeline.clips.push(
      createEditorClip({
        trackId: "picture",
        name: "Platform",
        artifactId: "a.mp4",
        duration: 300,
        sourceDuration: 360,
      }),
    );
    mocks.projects.set("p1", project(timeline));
    renderSpace();
    await screen.findByRole("heading", { name: "Night train" });
    await userEvent.click(screen.getByRole("button", { name: "Cut clips" }));
    fireEvent.click(screen.getByRole("button", { name: "Cut Platform here" }), {
      clientX: 180,
      detail: 1,
    });
    await waitFor(() => expect(storedTimeline()?.clips).toHaveLength(2));
    const [left, right] = [...(storedTimeline()?.clips ?? [])].sort((a, b) => a.start - b.start);
    expect(left.duration).toBe(90);
    expect(right).toMatchObject({ start: 90, duration: 210, sourceStart: 90 });
  });

  it("changes the montage's frame rate from the inspector, keeping the timing", async () => {
    const timeline = createEditorDocument();
    timeline.clips.push(
      createEditorClip({ trackId: "picture", name: "a", artifactId: "a.mp4", duration: 150 }),
    );
    mocks.projects.set("p1", project(timeline));
    renderSpace();
    await screen.findByRole("heading", { name: "Night train" });
    fireEvent.change(screen.getByRole("combobox", { name: "Frame rate" }), {
      target: { value: "24" },
    });
    await waitFor(() => expect(storedTimeline()?.frameRate.base).toBe(24));
    expect(storedTimeline()?.clips[0].duration).toBe(120);
    fireEvent.change(screen.getByRole("combobox", { name: "Format" }), {
      target: { value: "9:16" },
    });
    await waitFor(() => expect(storedTimeline()?.width).toBe(1080));
    expect(storedTimeline()?.height).toBe(1920);
  });

  it("appends a chain handed over by the video, cut at each takeover, and files its clips", async () => {
    mocks.projects.set("p1", project());
    const applied = vi.fn();
    renderSpace({
      pendingCuts: [
        { artifact: clip("a.mp4", { projectIds: [] }), outSeconds: 9.5 },
        { artifact: clip("b.mp4", { projectIds: [] }) },
      ],
      onPendingCutsApplied: applied,
    });
    await waitFor(() => expect(storedTimeline()?.clips).toHaveLength(2));
    expect(applied).toHaveBeenCalledTimes(1);
    const [a, b] = storedTimeline()?.clips ?? [];
    expect(a).toMatchObject({ artifactId: "a.mp4", start: 0, duration: 285 });
    expect(b).toMatchObject({ artifactId: "b.mp4", start: 285 });
    await waitFor(() => expect(mocks.filed).toEqual(["a.mp4", "b.mp4"]));
  });

  it("makes an untitled project by its first edit, once, never by opening", async () => {
    const { onPlace } = renderSpace({ projectId: undefined });
    expect(await screen.findByRole("heading", { name: "Untitled project" })).toBeInTheDocument();
    expect(mocks.saves).toEqual([]);
    const text = screen.getByRole("button", { name: "Text" });
    // Two edits, the second while the first is still making the project.
    fireEvent.click(text);
    fireEvent.click(text);
    await waitFor(() =>
      expect(onPlace).toHaveBeenCalledWith(
        expect.objectContaining({ place: "project", space: "timeline", mode: "audio" }),
      ),
    );
    const made = mocks.saves.filter((save) => save.expected === null);
    expect(made).toHaveLength(1);
    const saved = mocks.projects.get(made[0].id) as StudioProject;
    await waitFor(() =>
      expect(
        (mocks.projects.get(made[0].id) as StudioProject).document.timeline.clips,
      ).toHaveLength(2),
    );
    expect(saved.name).toBe("Untitled project");
  });

  it("opens a project written without a montage on an empty cut", async () => {
    const bare = project();
    mocks.projects.set("p1", {
      ...bare,
      document: { ...bare.document, timeline: undefined },
    });
    renderSpace();
    expect(await screen.findByRole("heading", { name: "Night train" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Export" })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Text" }));
    await waitFor(() => expect(storedTimeline()?.clips).toHaveLength(1));
  });

  it("leaves for Create only once the cut it shows is saved", async () => {
    mocks.projects.set("p1", project());
    const { saveProject } = await import("../lib/studio/projects");
    let release = () => {};
    vi.mocked(saveProject).mockImplementationOnce((async (
      saved: StudioProject,
      expected: number | null,
    ) => {
      await new Promise<void>((resolve) => {
        release = resolve;
      });
      mocks.saves.push({ id: saved.id, expected });
      const row = { ...structuredClone(saved), revision: (expected ?? 0) + 1 };
      mocks.projects.set(saved.id, row);
      return structuredClone(row);
    }) as never);
    const { onPlace } = renderSpace();
    await screen.findByRole("heading", { name: "Night train" });
    await userEvent.click(screen.getByRole("button", { name: "Text" }));
    const space = screen.getByRole("group", { name: "Project space" });
    await userEvent.click(within(space).getByRole("button", { name: "Create" }));
    expect(onPlace).not.toHaveBeenCalled();
    release();
    await waitFor(() =>
      expect(onPlace).toHaveBeenCalledWith({ place: "project", projectId: "p1", mode: "audio" }),
    );
    expect(storedTimeline()?.clips).toHaveLength(1);
  });

  it("offers nothing to edit while the project is being read", async () => {
    const { getProject } = await import("../lib/studio/projects");
    vi.mocked(getProject).mockImplementationOnce(() => new Promise(() => {}));
    renderSpace();
    // An edit here would make an untitled project in place of the one opening.
    expect(screen.queryByRole("button", { name: "Text" })).toBeNull();
    expect(mocks.saves).toEqual([]);
  });

  it("gives a chain from outside any project a project of its own", async () => {
    mocks.projects.set("p1", project());
    window.localStorage.setItem("os-june:studio-project", "p1");
    const { onPlace } = renderSpace({
      projectId: undefined,
      pendingCuts: [{ artifact: clip("a.mp4", { projectIds: [] }), outSeconds: 9.5 }],
    });
    await waitFor(() =>
      expect(onPlace).toHaveBeenCalledWith(
        expect.objectContaining({ place: "project", space: "timeline" }),
      ),
    );
    const made = mocks.saves.find((save) => save.expected === null);
    expect(made?.id).not.toBe("p1");
    // The last project opened is left as it was.
    expect(storedTimeline()?.clips).toHaveLength(0);
  });

  it("refuses an edit that would make the project too large to save, before showing it", async () => {
    const heavy = project();
    // The native store's limit is 8 MiB a document.
    heavy.document.script = "x".repeat(8 * 1024 * 1024);
    mocks.projects.set("p1", heavy);
    renderSpace();
    await screen.findByRole("heading", { name: "Night train" });
    await userEvent.click(screen.getByRole("button", { name: "Text" }));
    expect(await screen.findByText(/too large to save/)).toBeInTheDocument();
    expect(mocks.saves).toEqual([]);
    expect(document.querySelectorAll(".project-timeline-clip")).toHaveLength(0);
  });

  it("appends the film's selected takes after the last picture, cut at each takeover", async () => {
    const timeline = createEditorDocument();
    timeline.clips.push(
      createEditorClip({ trackId: "picture", name: "First", artifactId: "x.mp4", duration: 30 }),
      // Music runs longer than the picture: the takes still follow the picture.
      createEditorClip({ trackId: "music", name: "Score", artifactId: "s.mp3", duration: 300 }),
    );
    const film = project(timeline);
    film.document.shots = [
      { ...newShot(0), id: "s1", activeTakeId: "first.mp4" },
      { ...newShot(1), id: "s2", activeTakeId: "second.mp4" },
    ];
    mocks.projects.set("p1", film);
    mocks.gallery = [
      clip("first.mp4"),
      clip("second.mp4", { parentId: "first.mp4", parentHandoffSeconds: 4.5 }),
    ];
    renderSpace();
    await screen.findByRole("heading", { name: "Night train" });
    await userEvent.click(screen.getByRole("button", { name: "Add" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: /Append selected takes/ }));
    await waitFor(() => expect(storedTimeline()?.clips).toHaveLength(4));
    const clips = storedTimeline()?.clips ?? [];
    expect(clips.find((c) => c.artifactId === "first.mp4")).toMatchObject({
      start: 30,
      duration: 135,
    });
    expect(clips.find((c) => c.artifactId === "second.mp4")).toMatchObject({ start: 165 });
  });

  it("says so, and changes nothing, when the picture track is locked", async () => {
    const timeline = createEditorDocument();
    timeline.tracks[0].locked = true;
    const film = project(timeline);
    film.document.shots = [{ ...newShot(0), id: "s1", activeTakeId: "a.mp4" }];
    mocks.projects.set("p1", film);
    renderSpace();
    await screen.findByRole("heading", { name: "Night train" });
    await userEvent.click(screen.getByRole("button", { name: "Add" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: /Append selected takes/ }));
    expect(
      await screen.findByText("Unlock and show the picture track before appending takes."),
    ).toBeInTheDocument();
    expect(mocks.saves).toEqual([]);
  });

  it("drops a file measured for a project the timeline has since left", async () => {
    mocks.projects.set("p1", project());
    mocks.projects.set("p2", { ...project(), id: "p2", name: "Lemon ad" });
    mocks.mediaDelay = 50;
    const view = renderSpace();
    await userEvent.click(await screen.findByRole("button", { name: "Add a.mp4" }));
    view.rerender(
      <TimelineSpace projectId="p2" mode="audio" catalog={catalog} onPlace={view.onPlace} />,
    );
    await screen.findByRole("heading", { name: "Lemon ad" });
    await new Promise((resolve) => setTimeout(resolve, 120));
    expect(mocks.saves).toEqual([]);
  });

  it("files the exported film in the project", async () => {
    const timeline = createEditorDocument();
    timeline.clips.push(
      createEditorClip({ trackId: "picture", name: "a", artifactId: "a.mp4", duration: 30 }),
    );
    mocks.projects.set("p1", project(timeline));
    mocks.record.mockResolvedValue({ blob: new Blob(["x"]), extension: "webm", warnings: [] });
    mocks.saveRender.mockResolvedValue(clip("render.webm", { projectIds: [] }));
    renderSpace();
    await screen.findByRole("heading", { name: "Night train" });
    await userEvent.click(screen.getByRole("button", { name: "Export" }));
    await userEvent.click(await screen.findByRole("button", { name: "Export the film" }));
    await waitFor(() => expect(mocks.filed).toEqual(["render.webm"]));
    expect(mocks.saveRender).toHaveBeenCalledWith(expect.any(String), "webm", {
      kind: "video",
      model: "assembly",
      prompt: "Night train",
    });
  });

  it("opens a vanished project as an untitled timeline", async () => {
    const { onPlace } = renderSpace({ projectId: "gone" });
    await waitFor(() =>
      expect(onPlace).toHaveBeenCalledWith({ place: "project", mode: "audio", space: "timeline" }),
    );
  });
});

describe("adding a film an app produced", () => {
  it("lays its shots and its line in the cut, and files them", async () => {
    mocks.projects.set("p1", project());
    mocks.gallery = [
      clip("a.mp4", { projectIds: [] }),
      clip("b.mp4", { projectIds: [] }),
      clip("line.mp3", { kind: "speech", prompt: "Get in.", projectIds: [] }),
    ];
    const definition = JSON.stringify({
      nodes: [
        { id: "s1", type: "video", params: {} },
        { id: "s2", type: "video", params: {} },
        { id: "l1", type: "tts", params: {} },
        { id: "assemble", type: "assemble", params: {} },
      ],
      edges: [
        { id: "e1", source: "s1", target: "assemble", targetPort: "clips" },
        { id: "e2", source: "s2", target: "assemble", targetPort: "clips" },
        { id: "e3", source: "l1", target: "assemble", targetPort: "dialogue" },
      ],
    });
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "workflow_run_list")
        return [
          { id: "run-1", workflowId: "w", name: "Neon alley", status: "completed", definition },
        ];
      if (command === "workflow_run_get")
        return {
          run: { id: "run-1", name: "Neon alley", status: "completed", definition },
          nodes: [
            {
              nodeId: "s1",
              status: "done",
              output: JSON.stringify({
                kind: "video",
                artifactId: "a.mp4",
                parentHandoffSeconds: 4.5,
              }),
            },
            {
              nodeId: "s2",
              status: "done",
              output: JSON.stringify({ kind: "video", artifactId: "b.mp4" }),
            },
            {
              nodeId: "l1",
              status: "done",
              output: JSON.stringify({ kind: "audio", artifactId: "line.mp3", atSeconds: 2.4 }),
            },
          ],
        };
      return [];
    });
    renderSpace();
    await screen.findByRole("heading", { name: "Night train" });
    await userEvent.click(screen.getByRole("button", { name: "Add" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: /Neon alley/ }));
    await waitFor(() => expect(storedTimeline()?.clips).toHaveLength(3));
    const clips = storedTimeline()?.clips ?? [];
    expect(clips.find((c) => c.artifactId === "a.mp4")).toMatchObject({ start: 0, duration: 135 });
    expect(clips.find((c) => c.artifactId === "b.mp4")).toMatchObject({ start: 135 });
    expect(clips.find((c) => c.artifactId === "line.mp3")).toMatchObject({
      trackId: "dialogue",
      start: 72,
    });
    await waitFor(() => expect(mocks.filed).toEqual(["a.mp4", "b.mp4", "line.mp3"]));
    expect(screen.getByText("Neon alley is in the timeline.")).toBeInTheDocument();
  });
});
