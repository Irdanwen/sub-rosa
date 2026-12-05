/**
 * "Review the cut" came with Assemble into the timeline (ADR-0170): a model
 * that can see looks at one frame per picture clip and says what is weak.
 * Best-effort: a refusal is "no opinion", never an error.
 */

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MediaCatalog, StudioArtifact } from "../lib/studio/types";

const hoisted = vi.hoisted(() => ({
  mediaJson: vi.fn(),
  extractFrameAt: vi.fn(),
}));

vi.mock("../lib/studio/editor/compositor", () => ({
  EditorCompositor: class {
    prepare = vi.fn(async () => {});
    seek = vi.fn(async () => {});
    dispose = vi.fn();
  },
  recordEditor: vi.fn(),
}));
vi.mock("../lib/studio/client", () => ({ mediaJson: hoisted.mediaJson, mediaBinary: vi.fn() }));
vi.mock("../lib/studio/frames", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/frames")>()),
  extractFrameAt: hoisted.extractFrameAt,
}));
vi.mock("../lib/studio/artifacts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/artifacts")>()),
  artifactSrc: (artifact: { path: string }) => `asset://${artifact.path}`,
}));

import { ProjectTimeline } from "../components/studio/ProjectTimeline";
import { createEditorClip, createEditorDocument } from "../lib/studio/editor/document";

function shot(id: string): StudioArtifact {
  return {
    id,
    kind: "video",
    path: `/gallery/${id}`,
    fileName: id,
    bytes: 1000,
    model: "seedance",
    prompt: `prompt for ${id}`,
    createdAt: 1,
  };
}

const catalog = {
  backend: "carpe-diem",
  models: [{ id: "kimi-k3", mediaType: "text", name: "Kimi", supportsVision: true }],
} as unknown as MediaCatalog;

function montage() {
  const doc = createEditorDocument();
  doc.clips.push(
    createEditorClip({ trackId: "picture", name: "a", artifactId: "a.mp4", duration: 90 }),
    createEditorClip({
      trackId: "picture",
      name: "b",
      artifactId: "b.mp4",
      start: 90,
      duration: 90,
    }),
  );
  return doc;
}

function renderTimeline(withCatalog: MediaCatalog = catalog) {
  render(
    <ProjectTimeline
      value={montage()}
      onChange={() => {}}
      artifacts={[shot("a.mp4"), shot("b.mp4")]}
      name="Neon alley"
      catalog={withCatalog}
      onExportArtifact={async () => {}}
      exportDisabled={false}
      onExportStart={() => true}
      onExportEnd={() => {}}
    />,
  );
  return screen.getByRole("button", { name: "Review the cut" });
}

beforeEach(() => {
  hoisted.mediaJson.mockReset();
  hoisted.extractFrameAt
    .mockReset()
    .mockResolvedValue({ dataUrl: "data:image/jpeg;base64,AA", timeSeconds: 1 });
});

describe("reviewing the cut", () => {
  it("shows one frame per shot to a judge, and reports what is weak", async () => {
    hoisted.mediaJson.mockResolvedValue({
      choices: [
        {
          message: {
            content:
              '{"score": 5, "summary": "The middle sags.", "weakest": [{"label": "Shot 2", "why": "the coat reads blue"}]}',
          },
        },
      ],
    });
    fireEvent.click(renderTimeline());
    await waitFor(() => expect(hoisted.mediaJson).toHaveBeenCalledTimes(1));
    expect(hoisted.extractFrameAt).toHaveBeenCalledTimes(2);
    // The middle of each clip's own window: 45 frames at 30 fps.
    expect(hoisted.extractFrameAt).toHaveBeenCalledWith("asset:///gallery/a.mp4", 1.5);
    const [path, body] = hoisted.mediaJson.mock.calls[0] as [string, Record<string, unknown>];
    expect(path).toBe("/chat/completions");
    const messages = body.messages as Array<{ content: Array<Record<string, unknown>> }>;
    expect(messages[1].content.filter((part) => part.type === "image_url").length).toBe(2);
    expect(await screen.findByText(/5\/10 The middle sags\./)).toBeInTheDocument();
    expect(screen.getByText("Shot 2")).toBeInTheDocument();
    expect(screen.getByText(/the coat reads blue/)).toBeInTheDocument();
  });

  it("reviews the shots whose frames decode, and skips the one that will not", async () => {
    hoisted.extractFrameAt
      .mockRejectedValueOnce(new Error("no picture"))
      .mockResolvedValue({ dataUrl: "data:image/jpeg;base64,AA", timeSeconds: 1 });
    hoisted.mediaJson.mockResolvedValue({
      choices: [{ message: { content: '{"score": 9, "summary": "Fine."}' } }],
    });
    fireEvent.click(renderTimeline());
    await waitFor(() => expect(hoisted.mediaJson).toHaveBeenCalledTimes(1));
    const [, body] = hoisted.mediaJson.mock.calls[0] as [string, Record<string, unknown>];
    const messages = body.messages as Array<{ content: Array<Record<string, unknown>> }>;
    expect(messages[1].content.filter((part) => part.type === "image_url").length).toBe(1);
  });

  it("says it has nothing to say rather than failing", async () => {
    hoisted.mediaJson.mockRejectedValue(new Error("502"));
    fireEvent.click(renderTimeline());
    expect(await screen.findByText(/nothing to say/)).toBeInTheDocument();
    expect(screen.queryByText(/\/10/)).not.toBeInTheDocument();
  });

  it("says so when no model on the account can look at pictures, and spends nothing", async () => {
    fireEvent.click(
      renderTimeline({
        backend: "carpe-diem",
        models: [{ id: "blind", name: "Blind", mediaType: "text", offline: false }],
      } as unknown as MediaCatalog),
    );
    expect(await screen.findByText(/No model on this account/)).toBeInTheDocument();
    expect(hoisted.mediaJson).not.toHaveBeenCalled();
  });
});
