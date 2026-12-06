import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { closeHistory } from "@tiptap/pm/history";
import type { Editor } from "@tiptap/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/**
 * Illustrating a note (ADR-0177): the window that writes and sends the
 * prompt, the wait the note keeps in its own file, the picture landing
 * whether or not the note is open, a failure that says what to do next, and
 * a replacement that is offered, never applied.
 *
 * Rust is a fake `media_jobs` table here; the media client and the note
 * store are stubs. Every editor case ends on the markdown, because the wait
 * is only durable if the file holds it.
 */

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Set<(event: { payload: unknown }) => void>(),
  mediaJson: vi.fn(),
  getNote: vi.fn(),
  updateNote: vi.fn(),
  importNoteAssetFromGallery: vi.fn(),
  registerDownloadedArtifactDurably: vi.fn(),
  requestAddCredits: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (_name: string, handler: (event: { payload: unknown }) => void) => {
    mocks.listeners.add(handler);
    return Promise.resolve(() => mocks.listeners.delete(handler));
  },
}));
vi.mock("../lib/studio/client", async (original) => ({
  ...(await original<typeof import("../lib/studio/client")>()),
  mediaJson: mocks.mediaJson,
}));
vi.mock("../lib/tauri", async (original) => ({
  ...(await original<typeof import("../lib/tauri")>()),
  getNote: mocks.getNote,
  updateNote: mocks.updateNote,
}));
vi.mock("../lib/note-assets", async (original) => ({
  ...(await original<typeof import("../lib/note-assets")>()),
  importNoteAssetFromGallery: mocks.importNoteAssetFromGallery,
}));
vi.mock("../lib/studio/artifacts", async (original) => ({
  ...(await original<typeof import("../lib/studio/artifacts")>()),
  registerDownloadedArtifactDurably: mocks.registerDownloadedArtifactDurably,
}));
vi.mock("../lib/credits-events", async (original) => ({
  ...(await original<typeof import("../lib/credits-events")>()),
  requestAddCredits: mocks.requestAddCredits,
}));

const catalog = vi.hoisted(() => ({
  value: {
    backend: "carpe-diem" as const,
    models: [
      {
        id: "gpt-image-2-5-flare",
        name: "GPT Image 2.5 Flare",
        mediaType: "image" as const,
        offline: false,
        costCredits: 3.85,
        constraints: { aspectRatios: ["1:1", "16:9", "3:4"] },
      },
      { id: "z-image-turbo", name: "Z Image Turbo", mediaType: "image" as const, offline: false },
      {
        id: "llama-3.3-70b",
        name: "Llama",
        mediaType: "text" as const,
        offline: false,
        privacy: "anonymized",
      },
      {
        id: "qwen3-5-9b",
        name: "Qwen",
        mediaType: "text" as const,
        offline: false,
        privacy: "private",
      },
    ],
  },
}));

vi.mock("../lib/studio/catalog", async (original) => ({
  ...(await original<typeof import("../lib/studio/catalog")>()),
  fetchMediaCatalog: vi.fn(async () => catalog.value),
}));

import { NotePreview } from "../components/note-editor/NotePreview";
import {
  insertPendingImage,
  landPendingImages,
  requestIllustration,
} from "../components/note-editor/noteImageInsert";
import {
  draftIllustrationPrompt,
  landInMarkdown,
  noteOfJob,
  observeNoteIllustrations,
  offerProposal,
  privateDraftModel,
  proposalFor,
  queueIllustration,
  registerIllustrationTarget,
  resetNoteIllustrations,
  resolvedAsset,
  settleIllustration,
} from "../lib/note-illustration";
import type { MediaJob } from "../lib/studio/async-job";
import { isStudioOwned } from "../lib/studio/media-jobs-live";
import type { MediaCatalog } from "../lib/studio/types";

const ASSET = "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.webp";
const OLD = "a1b2c3d4-e5f6-5789-8abc-def012345678.png";

/** Stand-in for the `media_jobs` table. */
let rows: MediaJob[] = [];

function row(id: string, overrides: Partial<MediaJob> = {}): MediaJob {
  return {
    id,
    kind: "image",
    model: "gpt-image-2-5-flare",
    prompt: "A lighthouse at dusk",
    extension: "webp",
    status: "processing",
    source: "note:n1",
    clientContext: { aspectRatio: "16:9" },
    createdAt: "2026-12-04T10:00:00.000Z",
    updatedAt: "2026-12-04T10:00:00.000Z",
    ...overrides,
  };
}

function emit(job: MediaJob) {
  rows = rows.filter((entry) => entry.id !== job.id).concat(job);
  for (const listener of mocks.listeners) listener({ payload: job });
}

function invocations(command: string) {
  return mocks.invoke.mock.calls.filter(([name]) => name === command);
}

beforeEach(() => {
  rows = [];
  resetNoteIllustrations();
  window.localStorage.clear();
  mocks.listeners.clear();
  for (const mock of [
    mocks.invoke,
    mocks.mediaJson,
    mocks.getNote,
    mocks.updateNote,
    mocks.importNoteAssetFromGallery,
    mocks.registerDownloadedArtifactDurably,
    mocks.requestAddCredits,
  ]) {
    mock.mockReset();
  }
  mocks.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === "media_job_list") return rows;
    if (command === "media_job_dismiss") {
      rows = rows.filter((entry) => entry.id !== args?.id);
      return undefined;
    }
    if (command === "media_job_queue") {
      const request = args?.request as Record<string, unknown>;
      const queued = row(String(request.jobId), {
        status: "queued",
        model: String(request.model),
        prompt: String(request.prompt),
        source: String(request.source),
        clientContext: request.clientContext as Record<string, unknown>,
      });
      rows.push(queued);
      return queued;
    }
    return undefined;
  });
  mocks.importNoteAssetFromGallery.mockResolvedValue({ id: ASSET });
  mocks.registerDownloadedArtifactDurably.mockResolvedValue(undefined);
  mocks.updateNote.mockResolvedValue(undefined);
});

afterEach(() => {
  vi.useRealTimers();
});

/* ---- Whose job it is, and the prompt ------------------------------------ */

describe("a note's picture, as a job", () => {
  it("is queued under the note, and the Studio leaves it alone", () => {
    expect(noteOfJob({ source: "note:n1" })).toBe("n1");
    expect(noteOfJob({ source: "studio" })).toBeUndefined();
    expect(noteOfJob({ source: "note:" })).toBeUndefined();
    expect(isStudioOwned({ source: "note:n1" })).toBe(false);
  });

  it("swaps the wait for the file wherever the body names it", () => {
    expect(
      landInMarkdown("a\n\n![x](note-job:j1){width=50%}\n\n![](note-job:j10)", "j1", ASSET),
    ).toBe(`a\n\n![x](note-asset:${ASSET}){width=50%}\n\n![](note-job:j10)`);
  });

  it("lets only a private text model read the passage", () => {
    expect(privateDraftModel(catalog.value as MediaCatalog)?.id).toBe("qwen3-5-9b");
    const anonymousOnly = {
      ...catalog.value,
      models: catalog.value.models.filter((model) => model.privacy !== "private"),
    };
    expect(privateDraftModel(anonymousOnly as MediaCatalog)).toBeUndefined();
    const encryptedOnly = {
      ...catalog.value,
      models: [
        {
          id: "e2ee-qwen-2-5-7b-p",
          name: "E",
          mediaType: "text",
          offline: false,
          privacy: "private",
        },
      ],
    };
    // Encrypted end to end: this plain call cannot reach it.
    expect(privateDraftModel(encryptedOnly as MediaCatalog)).toBeUndefined();
  });

  it("writes the prompt with one short private call, and keeps only the answer", async () => {
    mocks.mediaJson.mockResolvedValue({
      choices: [{ message: { content: '<think>hmm</think>\n"A lighthouse at dusk, fog"' } }],
    });
    const draft = await draftIllustrationPrompt(
      "We met at the lighthouse.",
      catalog.value as MediaCatalog,
    );
    expect(draft).toEqual({ prompt: "A lighthouse at dusk, fog", from: "model" });
    const [path, body] = mocks.mediaJson.mock.calls[0];
    expect(path).toBe("/chat/completions");
    expect(body.model).toBe("qwen3-5-9b");
    expect(body.max_tokens).toBeLessThanOrEqual(220);
    expect(body.messages[1].content).toBe("We met at the lighthouse.");
  });

  it("falls back to the passage, and says why, rather than failing", async () => {
    mocks.mediaJson.mockRejectedValue(new Error("offline"));
    const draft = await draftIllustrationPrompt("  The  harbour\nat noon ", {
      ...catalog.value,
    } as MediaCatalog);
    expect(draft.from).toBe("passage");
    expect(draft.prompt).toBe("The harbour at noon");
    expect(draft.reason).toMatch(/could not be written/);

    const none = await draftIllustrationPrompt("x", {
      ...catalog.value,
      models: [],
    } as MediaCatalog);
    expect(none.reason).toMatch(/No private text model/);
  });

  it("queues one durable row on the queue path, under the note", async () => {
    const id = await queueIllustration({
      noteId: "n1",
      model: "gpt-image-2-5-flare",
      prompt: " A lighthouse ",
      aspectRatio: "16:9",
      costCredits: 3.85,
    });
    const [[, args]] = invocations("media_job_queue");
    const request = (args as { request: Record<string, unknown> }).request;
    expect(request).toMatchObject({
      jobId: id,
      kind: "image",
      queuePath: "/image/generate/queue",
      retrievePath: "/image/generate/retrieve",
      source: "note:n1",
      costCredits: 3.85,
      clientContext: { aspectRatio: "16:9" },
    });
    expect(request.queueBody).toMatchObject({
      model: "gpt-image-2-5-flare",
      prompt: "A lighthouse",
      variants: 1,
      aspect_ratio: "16:9",
      format: "webp",
    });
  });

  it("drops the row of a clear refusal, and passes the refusal on", async () => {
    mocks.invoke.mockImplementationOnce(async () => {
      throw { code: "media_job_queue_failed", message: "No credits", details: { status: 402 } };
    });
    await expect(
      queueIllustration({ noteId: "n1", model: "m", prompt: "p" }),
    ).rejects.toMatchObject({ code: "media_job_queue_failed" });
    expect(invocations("media_job_dismiss")).toHaveLength(1);
  });
});

/* ---- When it lands -------------------------------------------------------- */

describe("a picture landing", () => {
  const done = (id: string, overrides: Partial<MediaJob> = {}) =>
    row(id, {
      status: "completed",
      artifactFileName: "gen-1.webp",
      artifactPath: "/gallery/gen-1.webp",
      artifactBytes: 2048,
      costCredits: 3.85,
      ...overrides,
    });

  it("goes to the open note, to the gallery, and then the row goes", async () => {
    const land = vi.fn(() => 1);
    const stop = registerIllustrationTarget("n1", { land });
    await settleIllustration(done("j1"));
    stop();
    expect(mocks.importNoteAssetFromGallery).toHaveBeenCalledWith("gen-1.webp");
    expect(mocks.registerDownloadedArtifactDurably).toHaveBeenCalledWith(
      { path: "/gallery/gen-1.webp", fileName: "gen-1.webp", bytes: 2048 },
      expect.objectContaining({ kind: "image", prompt: "A lighthouse at dusk", costCredits: 3.85 }),
    );
    expect(land).toHaveBeenCalledWith("j1", ASSET);
    expect(mocks.getNote).not.toHaveBeenCalled();
    expect(resolvedAsset("j1")).toBe(ASSET);
    expect(invocations("media_job_dismiss").map(([, args]) => args)).toEqual([{ id: "j1" }]);
  });

  it("rewrites a closed note where it is stored", async () => {
    mocks.getNote.mockResolvedValue({
      editedContent: "Intro\n\n![](note-job:j2)\n\nOutro",
      generatedContent: "old",
    });
    await settleIllustration(done("j2"));
    expect(mocks.updateNote).toHaveBeenCalledWith({
      noteId: "n1",
      editedContent: `Intro\n\n![](note-asset:${ASSET})\n\nOutro`,
    });
  });

  it("leaves a failure in place for the person, row and all", async () => {
    await settleIllustration(row("j3", { status: "failed", error: "boom", errorStatus: 500 }));
    expect(mocks.importNoteAssetFromGallery).not.toHaveBeenCalled();
    expect(invocations("media_job_dismiss")).toHaveLength(0);
  });

  it("offers a replacement instead of swapping it in", async () => {
    await settleIllustration(done("j4", { clientContext: { replace: OLD } }));
    expect(proposalFor("n1", OLD)).toMatchObject({ status: "ready", asset: ASSET });
    expect(mocks.updateNote).not.toHaveBeenCalled();
    expect(mocks.registerDownloadedArtifactDurably).toHaveBeenCalled();
  });

  it("is observed from Rust's rows at start and from its events after", async () => {
    rows = [done("j5")];
    mocks.getNote.mockResolvedValue({ editedContent: "![](note-job:j5)" });
    const stop = observeNoteIllustrations();
    await waitFor(() => expect(mocks.updateNote).toHaveBeenCalledTimes(1));
    act(() => emit(done("j6", { source: "studio" })));
    act(() => emit(done("j7", { status: "processing" })));
    stop();
    expect(mocks.importNoteAssetFromGallery).toHaveBeenCalledTimes(1);
  });
});

/* ---- In the editor --------------------------------------------------------- */

function mountNote(markdown: string) {
  const onChange = vi.fn();
  const view = render(<NotePreview noteId="n1" markdown={markdown} onChange={onChange} />);
  const editable = view.container.querySelector(".note-preview") as HTMLElement;
  const saved = () => {
    fireEvent.blur(editable);
    return onChange.mock.calls.at(-1)?.[1] as string;
  };
  const editor = () => {
    const found = (editable as unknown as { editor?: Editor }).editor;
    if (!found) throw new Error("no editor");
    return found;
  };
  return { view, saved, editor, onChange };
}

describe("the wait in the note", () => {
  it("shows the render's veil, then the picture, in the file too", async () => {
    rows = [row("j1", { status: "processing" })];
    const stop = observeNoteIllustrations();
    const { saved } = mountNote("![](note-job:j1)");
    expect(await screen.findByText("Making the image")).toBeTruthy();
    await act(async () => {
      emit(
        row("j1", {
          status: "completed",
          artifactFileName: "gen.webp",
          artifactPath: "/g/gen.webp",
        }),
      );
    });
    await waitFor(() => expect(saved()).toBe(`![](note-asset:${ASSET})`));
    stop();
  });

  it("writes the arrival at once when nobody is typing in the note", async () => {
    rows = [row("j8", { status: "processing" })];
    const stop = observeNoteIllustrations();
    const { onChange } = mountNote("Read only\n\n![](note-job:j8)");
    await screen.findByText("Making the image");
    expect(onChange).not.toHaveBeenCalled();
    await act(async () => {
      emit(
        row("j8", { status: "completed", artifactFileName: "a.webp", artifactPath: "/g/a.webp" }),
      );
    });
    // No blur: the note was only being looked at, and is written all the same.
    await waitFor(() =>
      expect(onChange).toHaveBeenLastCalledWith("n1", `Read only\n\n![](note-asset:${ASSET})`),
    );
    stop();
  });

  it("says what failed and what to do, and removes it when asked", async () => {
    rows = [row("j2", { status: "failed", error: "Payment required", errorStatus: 402 })];
    const stop = observeNoteIllustrations();
    const { saved } = mountNote("Before\n\n![](note-job:j2)");
    expect(await screen.findByText("The image could not be made")).toBeTruthy();
    expect(screen.getByText(/Not enough credits/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Add credits" }));
    expect(mocks.requestAddCredits).toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Change the prompt or model" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(saved()).toBe("Before"));
    expect(invocations("media_job_dismiss").map(([, args]) => args)).toEqual([{ id: "j2" }]);
    stop();
  });

  it("asks again under a new job, and the file follows", async () => {
    rows = [row("j3", { status: "failed", error: "upstream", errorStatus: 503 })];
    const stop = observeNoteIllustrations();
    const { saved } = mountNote("![](note-job:j3)");
    fireEvent.click(await screen.findByRole("button", { name: "Try again" }));
    await waitFor(() => expect(invocations("media_job_queue")).toHaveLength(1));
    const next = (invocations("media_job_queue")[0][1] as { request: { jobId: string } }).request
      .jobId;
    await waitFor(() => expect(saved()).toBe(`![](note-job:${next})`));
    expect(rows.map((entry) => entry.id)).toEqual([next]);
    stop();
  });

  it("is honest about a render that belongs to another device", async () => {
    const stop = observeNoteIllustrations();
    mountNote("![](note-job:elsewhere)");
    expect(await screen.findByText("This image is being made on another device")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Make it again" })).toBeTruthy();
    stop();
  });

  it("lands at once from an older copy of the note, from the ledger", async () => {
    const land = registerIllustrationTarget("other", { land: () => 0 });
    await settleIllustration(
      row("j4", {
        source: "note:other",
        status: "completed",
        artifactFileName: "g.webp",
        artifactPath: "/g/g.webp",
      }),
    );
    land();
    const { saved } = mountNote("![](note-job:j4)");
    await waitFor(() => expect(saved()).toBe(`![](note-asset:${ASSET})`));
  });
});

describe("the window that makes the picture", () => {
  it("writes the prompt from the passage, shows the price, and inserts an undoable wait", async () => {
    mocks.mediaJson.mockResolvedValue({
      choices: [{ message: { content: "A lighthouse in fog" } }],
    });
    const { saved, editor } = mountNote("We met at the lighthouse.");
    await waitFor(() => expect(() => editor()).not.toThrow());
    act(() =>
      requestIllustration(editor(), {
        kind: "passage",
        passage: "We met at the lighthouse.",
        pos: editor().state.doc.content.size - 1,
      }),
    );
    const dialog = await screen.findByRole("dialog", { name: "Illustrate this passage" });
    // A stage lent to the note: the app's theme, not the Studio's dark room.
    expect(dialog.getAttribute("data-stage-room")).toBe("app");
    const field = (await screen.findByDisplayValue("A lighthouse in fog")) as HTMLTextAreaElement;
    expect(dialog.textContent).toMatch(/private model/);
    expect(dialog.textContent).toMatch(/3\.9 credits|3,9 credits/);
    fireEvent.change(field, { target: { value: "A lighthouse in thick fog" } });
    fireEvent.click(screen.getByRole("button", { name: "Generate" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const request = (invocations("media_job_queue")[0][1] as { request: Record<string, unknown> })
      .request;
    expect(request.prompt).toBe("A lighthouse in thick fog");
    expect(request.costCredits).toBe(3.85);
    expect(saved()).toBe(`We met at the lighthouse.\n\n![](note-job:${request.jobId})`);
    act(() => {
      editor().commands.undo();
    });
    expect(saved()).toBe("We met at the lighthouse.");
    // The render itself is not cancelled by an undo: it lands in the gallery.
    expect(invocations("media_job_dismiss")).toHaveLength(0);
  });

  it("is reached from the selection's menu, with the passage selected", async () => {
    mocks.mediaJson.mockResolvedValue({ choices: [{ message: { content: "Fog" } }] });
    const { view } = mountNote("The harbour at noon.\n\nSomething else.");
    const editable = view.container.querySelector(".note-preview") as HTMLElement;
    editable.focus();
    fireEvent.focus(editable);
    const range = document.createRange();
    range.selectNodeContents(editable.children[0]);
    window.getSelection()?.removeAllRanges();
    window.getSelection()?.addRange(range);
    document.dispatchEvent(new Event("selectionchange"));
    fireEvent.click(await screen.findByLabelText("Rewrite"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Illustrate this passage" }));
    const dialog = await screen.findByRole("dialog", { name: "Illustrate this passage" });
    expect(dialog.querySelector("blockquote")?.textContent).toBe("The harbour at noon.");
    await screen.findByDisplayValue("Fog");
    expect(mocks.mediaJson.mock.calls[0][1].messages[1].content).toBe("The harbour at noon.");
  });

  it("keeps the window open on a refusal, with the next step named", async () => {
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "media_job_queue") {
        throw { code: "media_job_queue_failed", message: "Payment", details: { status: 402 } };
      }
      return command === "media_job_list" ? [] : undefined;
    });
    const { editor, saved } = mountNote("Text");
    await waitFor(() => expect(() => editor()).not.toThrow());
    act(() => requestIllustration(editor(), { kind: "prompt", pos: 5 }));
    const field = await screen.findByRole("textbox", { name: "Prompt" });
    fireEvent.change(field, { target: { value: "A cat" } });
    await waitFor(() =>
      expect((screen.getByRole("button", { name: "Generate" }) as HTMLButtonElement).disabled).toBe(
        false,
      ),
    );
    fireEvent.click(screen.getByRole("button", { name: "Generate" }));
    expect(await screen.findByText(/Not enough credits/)).toBeTruthy();
    expect(screen.getByRole("dialog")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add credits" })).toBeTruthy();
    expect(saved()).toBe("Text");
  });

  it("offers a replacement beside the picture, and swaps only when chosen", async () => {
    const { saved, onChange } = mountNote(`![Harbour](note-asset:${OLD})`);
    act(() =>
      offerProposal({
        jobId: "j9",
        noteId: "n1",
        target: OLD,
        model: "m",
        prompt: "p",
        status: "ready",
        asset: ASSET,
      }),
    );
    expect(await screen.findByText("A new image for this place")).toBeTruthy();
    expect(saved()).toBe(`![Harbour](note-asset:${OLD})`);
    fireEvent.click(screen.getByRole("button", { name: "Use this image" }));
    // Written at once: the press was on the offer, so no blur of the text follows.
    expect(onChange).toHaveBeenLastCalledWith("n1", `![Harbour](note-asset:${ASSET})`);
    await waitFor(() => expect(saved()).toBe(`![Harbour](note-asset:${ASSET})`));
    expect(screen.queryByText("A new image for this place")).toBeNull();
  });

  it("keeps the current picture when the offer is declined", async () => {
    const { saved } = mountNote(`![](note-asset:${OLD})`);
    act(() =>
      offerProposal({
        jobId: "j10",
        noteId: "n1",
        target: OLD,
        model: "m",
        prompt: "p",
        status: "running",
      }),
    );
    fireEvent.click(await screen.findByRole("button", { name: "Keep the current one" }));
    expect(screen.queryByText(/A new image is being made/)).toBeNull();
    expect(saved()).toBe(`![](note-asset:${OLD})`);
    expect(proposalFor("n1", OLD)).toBeUndefined();
  });

  it("puts a wait where it was asked for, straight from the editor", async () => {
    const { editor, saved } = mountNote("One");
    await waitFor(() => expect(() => editor()).not.toThrow());
    act(() => {
      insertPendingImage(editor(), 4, "jx");
    });
    expect(saved()).toBe("One\n\n![](note-job:jx)");
    // Arriving is not something the person did: one undo takes the picture
    // away whole, rather than putting the wait back.
    act(() => {
      // Long after the insertion: its own step in history, were it one.
      editor().view.dispatch(closeHistory(editor().state.tr));
      landPendingImages(editor(), "jx", ASSET);
    });
    expect(saved()).toBe(`One\n\n![](note-asset:${ASSET})`);
    act(() => {
      editor().commands.undo();
    });
    expect(saved()).toBe("One");
  });
});
