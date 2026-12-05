/**
 * The timeline's editable export (ADR-0031, the finishing path), now that it
 * absorbed Assemble's: named after the project, the cut's own trims in the
 * document, a sound's real length, and the subtitles of generated lines.
 */

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { StudioArtifact } from "../lib/studio/types";

const hoisted = vi.hoisted(() => ({ invoke: vi.fn(), record: vi.fn(), save: vi.fn() }));

vi.mock("../lib/studio/editor/compositor", () => ({
  EditorCompositor: class {
    prepare = vi.fn(async () => {});
    seek = vi.fn(async () => {});
    dispose = vi.fn();
  },
  recordEditor: hoisted.record,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: hoisted.invoke }));
vi.mock("../lib/studio/artifacts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/artifacts")>()),
  artifactSrc: (artifact: { path: string }) => `asset://${artifact.path}`,
  saveArtifactFromBase64: hoisted.save,
}));

import { ProjectTimeline } from "../components/studio/ProjectTimeline";
import {
  createEditorClip,
  createEditorDocument,
  type EditorDocument,
} from "../lib/studio/editor/document";

function file(id: string, kind: StudioArtifact["kind"], prompt = `prompt for ${id}`) {
  return {
    id,
    kind,
    path: `/gallery/${id}`,
    fileName: id,
    bytes: 1000,
    model: "m",
    prompt,
    createdAt: 1,
  } satisfies StudioArtifact;
}

const FILES = [
  file("a.mp4", "video"),
  file("b.mp4", "video"),
  file("line.mp3", "speech", "Get in the car."),
  file("score.mp3", "music", "a score"),
];

/** A chain cut at 9.5 s, a line at one second, a twelve-second score. */
function montage(): EditorDocument {
  const doc = createEditorDocument();
  doc.clips.push(
    createEditorClip({
      trackId: "picture",
      name: "a",
      artifactId: "a.mp4",
      duration: 285,
      sourceDuration: 360,
    }),
    createEditorClip({
      trackId: "picture",
      name: "b",
      artifactId: "b.mp4",
      start: 285,
      duration: 360,
    }),
    createEditorClip({
      trackId: "dialogue",
      name: "line",
      artifactId: "line.mp3",
      start: 30,
      duration: 60,
    }),
    createEditorClip({
      trackId: "music",
      name: "a score",
      artifactId: "score.mp3",
      duration: 360,
    }),
  );
  return doc;
}

function bundleCall() {
  const call = hoisted.invoke.mock.calls.find(([command]) => command === "export_timeline_bundle");
  return call?.[1] as { request: Record<string, unknown> } | undefined;
}

function renderTimeline(value = montage()) {
  render(
    <ProjectTimeline
      value={value}
      onChange={() => {}}
      artifacts={FILES}
      name="Neon alley"
      onExportArtifact={async () => {}}
      exportDisabled={false}
      onExportStart={() => true}
      onExportEnd={() => {}}
    />,
  );
}

beforeEach(() => {
  hoisted.invoke.mockReset().mockResolvedValue({
    directory: "/out/Neon alley.timeline",
    documentPath: "/out/Neon alley.timeline/Neon alley.fcpxml",
    mediaCount: 4,
  });
});

async function exportBundle() {
  await userEvent.click(screen.getByRole("button", { name: "Export" }));
  await userEvent.click(await screen.findByRole("button", { name: "Export montage bundle" }));
  await waitFor(() => expect(bundleCall()).toBeDefined());
  return bundleCall() as { request: Record<string, unknown> };
}

describe("exporting the montage for an editor", () => {
  it("writes a bundle named after the project, with the cut's own trims", async () => {
    renderTimeline();
    const payload = await exportBundle();
    // No destination crosses IPC: Rust opens the folder picker.
    expect(payload.request).not.toHaveProperty("directory");
    expect(payload.request).toMatchObject({ name: "Neon alley", extension: "fcpxml" });
    expect(payload.request.media).toEqual(
      expect.arrayContaining(["/gallery/a.mp4", "/gallery/b.mp4", "/gallery/score.mp3"]),
    );
    const doc = String(payload.request.document);
    // 9.5 s at 30 fps is 285 frames, and the second shot starts there.
    expect(doc).toContain('duration="285/30s"');
    expect(doc).toContain('offset="285/30s"');
    expect(doc).toContain('src="media/a.mp4"');
    expect(doc).not.toContain("/gallery/");
    expect(await screen.findByText("Your montage bundle is ready.")).toBeInTheDocument();
  });

  it("states a sound's real length, and carries the subtitles of generated lines", async () => {
    renderTimeline();
    const payload = await exportBundle();
    const doc = String(payload.request.document);
    expect(doc).toMatch(/<asset [^>]*name="a score"[^>]*duration="360\/30s"/);
    expect(String(payload.request.subtitles)).toContain("Get in the car.");
    expect(String(payload.request.subtitles)).toContain("00:00:01,000 --> 00:00:03,000");
  });

  it("says the montage is kept when the folder picker is closed", async () => {
    hoisted.invoke.mockImplementation(async (command: string) =>
      command === "export_timeline_bundle"
        ? { directory: "", documentPath: "", mediaCount: 0, cancelled: true }
        : undefined,
    );
    renderTimeline();
    await exportBundle();
    expect(await screen.findByText("Export cancelled. Your montage is saved.")).toBeInTheDocument();
  });

  it("keeps the subtitles when the cut must be rendered first", async () => {
    // A title cannot travel as an interchange edit: the film is rendered, and
    // the lines' subtitles still go beside it.
    hoisted.record.mockResolvedValue({ blob: new Blob(["x"]), extension: "webm", warnings: [] });
    hoisted.save.mockResolvedValue({
      ...file("render.webm", "video"),
      path: "/gallery/render.webm",
    });
    const value = montage();
    value.tracks.push({
      id: "titles",
      name: "Titles",
      kind: "video",
      locked: false,
      muted: false,
      hidden: false,
    });
    value.clips.push(
      createEditorClip({ trackId: "titles", name: "Title", title: "Night", duration: 30 }),
    );
    renderTimeline(value);
    await userEvent.click(screen.getByRole("button", { name: "Export" }));
    await userEvent.click(await screen.findByRole("button", { name: "Render and export bundle" }));
    await waitFor(() => expect(bundleCall()).toBeDefined());
    const payload = bundleCall() as { request: Record<string, unknown> };
    expect(String(payload.request.subtitles)).toContain("Get in the car.");
  });

  it("offers no export until there is something in the cut", () => {
    renderTimeline(createEditorDocument());
    expect(screen.getByRole("button", { name: "Export" })).toBeDisabled();
  });

  it("shows the empty monitor until the first clip, saying what goes there", () => {
    renderTimeline(createEditorDocument());
    expect(screen.getByText(/Drag a clip from the media onto a track/)).toBeInTheDocument();
    expect(document.querySelector(".project-timeline-screen .stage-idle")).not.toBeNull();
  });

  it("takes the empty monitor away once the cut has a clip", () => {
    renderTimeline();
    expect(document.querySelector(".project-timeline-screen .stage-idle")).toBeNull();
  });

  it("says how long the film takes to record, from the cut itself", async () => {
    renderTimeline();
    fireEvent.click(screen.getByRole("button", { name: "Export" }));
    // 645 frames at 30 fps: 21.5 seconds.
    expect(await screen.findByText(/about 21s/)).toBeInTheDocument();
  });
});
