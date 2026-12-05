/**
 * The desktop gallery: every Studio file in one place, with the phone's
 * folders, favourites and hidden items (ADR-0073 marks), and a file filed in
 * a folder kept out of the kind views.
 */

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { StudioGalleryDesktop } from "../components/studio/StudioGalleryDesktop";
import { CHIME_GAP_MS } from "../lib/studio/arrival";
import { STUDIO_MEDIA_CHANGED_EVENT } from "../lib/studio/creation-place";
import type { StudioArtifact } from "../lib/studio/types";

const tauri = vi.hoisted(() => ({ invoke: vi.fn() }));
const files = vi.hoisted(() => ({
  list: vi.fn(),
  remove: vi.fn(),
  exportCopy: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke, convertFileSrc: (p: string) => p }));
vi.mock("../lib/studio/artifacts", () => ({
  listArtifacts: files.list,
  deleteArtifact: files.remove,
  exportArtifact: files.exportCopy,
  artifactSrc: (artifact: { path: string }) => artifact.path,
}));
vi.mock("../lib/artifact-media", () => ({ useArtifactThumbnail: () => null }));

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
    createdAt: Date.now() - n * 1000,
  };
}
const ITEMS = [
  item(1, "image", "A lighthouse"),
  item(2, "video", "A tram"),
  item(3, "music", "A waltz"),
];

let library: { collections: unknown[]; marks: unknown[] };
beforeEach(() => {
  library = {
    collections: [{ id: "board", name: "Storyboard", createdAt: "", updatedAt: "" }],
    marks: [{ id: "m2", fileId: uuid(2), collectionId: "board", favorite: false, hidden: false }],
  };
  files.list.mockReset().mockResolvedValue(ITEMS);
  files.remove.mockReset().mockResolvedValue(undefined);
  files.exportCopy.mockReset().mockResolvedValue(undefined);
  tauri.invoke.mockReset().mockImplementation(async (command: string) => {
    if (command === "studio_library_list") return library;
    return undefined;
  });
});

const card = (name: string) => screen.queryByRole("button", { name: `Open ${name}` });

describe("the desktop gallery", () => {
  it("shows what is in no folder, by day, and narrows by kind", async () => {
    render(<StudioGalleryDesktop />);
    expect(await screen.findByRole("button", { name: "Open A lighthouse" })).toBeInTheDocument();
    expect(card("A waltz")).toBeInTheDocument();
    expect(card("A tram")).toBeNull();
    expect(screen.getByRole("heading", { name: "Today" })).toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Images", pressed: false }));
    expect(card("A lighthouse")).toBeInTheDocument();
    expect(card("A waltz")).toBeNull();
  });

  it("finds a filed file by search, and inside its folder", async () => {
    render(<StudioGalleryDesktop />);
    await screen.findByRole("button", { name: "Open A lighthouse" });
    await userEvent.type(screen.getByRole("searchbox", { name: "Search the gallery" }), "tram");
    expect(card("A tram")).toBeInTheDocument();
    await userEvent.clear(screen.getByRole("searchbox", { name: "Search the gallery" }));

    await userEvent.click(screen.getByRole("button", { name: "Collections", pressed: false }));
    await userEvent.click(screen.getByRole("button", { name: /Storyboard/ }));
    expect(card("A tram")).toBeInTheDocument();
    expect(card("A lighthouse")).toBeNull();
  });

  it("favourites a file and files it into a folder", async () => {
    render(<StudioGalleryDesktop />);
    await screen.findByRole("button", { name: "Open A lighthouse" });
    const lighthouse = screen
      .getByRole("button", { name: "Open A lighthouse" })
      .closest("figure") as HTMLElement;

    await userEvent.click(within(lighthouse).getByRole("button", { name: "Add to favorites" }));
    await waitFor(() =>
      expect(tauri.invoke).toHaveBeenCalledWith("studio_library_mark", {
        request: { ids: [ITEMS[0].fileName], favorite: true },
      }),
    );

    await userEvent.click(within(lighthouse).getByRole("button", { name: "Add to a collection" }));
    const dialog = await screen.findByRole("dialog", { name: "Add to a collection" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Storyboard" }));
    await waitFor(() =>
      expect(tauri.invoke).toHaveBeenCalledWith("studio_library_mark", {
        request: { ids: [ITEMS[0].fileName], collectionId: "board" },
      }),
    );
    // Filed, it leaves All.
    expect(card("A lighthouse")).toBeNull();
  });

  it("asks before deleting a file", async () => {
    render(<StudioGalleryDesktop />);
    await screen.findByRole("button", { name: "Open A waltz" });
    const waltz = screen
      .getByRole("button", { name: "Open A waltz" })
      .closest("figure") as HTMLElement;
    await userEvent.click(within(waltz).getByRole("button", { name: "Delete" }));
    const confirm = await screen.findByRole("dialog", { name: "Delete this item?" });
    await userEvent.click(within(confirm).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(files.remove).toHaveBeenCalledWith(ITEMS[2]));
  });

  it("closes the viewer before a dialog it opens, and keeps a hidden file in view", async () => {
    render(<StudioGalleryDesktop />);
    await userEvent.click(await screen.findByRole("button", { name: "Open A lighthouse" }));
    const viewer = await screen.findByRole("dialog", { name: /A lighthouse/ });
    await userEvent.click(within(viewer).getByRole("button", { name: "Hide" }));
    // Hidden, it leaves the grid but not the viewer that opened it.
    expect(screen.getByRole("dialog", { name: /A lighthouse/ })).toBeInTheDocument();
    await userEvent.click(within(viewer).getByRole("button", { name: "Add to a collection" }));
    expect(screen.queryByRole("dialog", { name: /A lighthouse/ })).toBeNull();
    expect(await screen.findByRole("dialog", { name: "Add to a collection" })).toBeInTheDocument();
  });
});

describe("a render landing in the media", () => {
  const play = vi.fn(async () => {});
  beforeEach(() => {
    play.mockClear();
    window.localStorage.clear();
    vi.stubGlobal(
      "Audio",
      class {
        volume = 1;
        play = play;
      },
    );
  });

  const figureOf = (name: string) => card(name)?.closest("figure");

  it("fades in once and chimes, but not on the first read nor for an import", async () => {
    render(<StudioGalleryDesktop />);
    await screen.findByRole("button", { name: "Open A lighthouse" });
    expect(figureOf("A lighthouse")).not.toHaveAttribute("data-arrived");
    expect(play).not.toHaveBeenCalled();

    const render1 = { ...item(9, "image", "A new render"), createdAt: Date.now() };
    const imported = { ...item(8, "image", "My own photo"), model: "", createdAt: Date.now() };
    files.list.mockResolvedValue([render1, imported, ...ITEMS]);
    window.dispatchEvent(new Event(STUDIO_MEDIA_CHANGED_EVENT));

    await waitFor(() => expect(figureOf("A new render")).toHaveAttribute("data-arrived", "true"));
    expect(figureOf("My own photo")).not.toHaveAttribute("data-arrived");
    expect(play).toHaveBeenCalledTimes(1);
    // Once: the mark goes when its fade ends.
    fireEvent.animationEnd(figureOf("A new render") as Element);
    expect(figureOf("A new render")).not.toHaveAttribute("data-arrived");
  });

  /** Fire a reload and let it finish: the next read has been taken in. */
  async function reloadAndSettle() {
    const calls = files.list.mock.calls.length;
    await act(async () => {
      window.dispatchEvent(new Event(STUDIO_MEDIA_CHANGED_EVENT));
      await Promise.resolve();
    });
    await waitFor(() => expect(files.list.mock.calls.length).toBe(calls + 1));
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  }

  it("says nothing for a render that lands in another project", async () => {
    let now = Date.now() + 60_000;
    const clock = vi.spyOn(Date, "now").mockImplementation(() => now);
    const mine = { ...item(1, "image", "A lighthouse"), projectIds: ["p1"] };
    files.list.mockResolvedValue([mine]);
    render(<StudioGalleryDesktop projectId="p1" />);
    await screen.findByRole("button", { name: "Open A lighthouse" });
    const elsewhere = {
      ...item(9, "image", "Another film's shot"),
      createdAt: now,
      projectIds: ["p2"],
    };
    files.list.mockResolvedValue([elsewhere, mine]);
    await reloadAndSettle();
    expect(play).not.toHaveBeenCalled();
    // Past the chime's gap, a render of this project does chime: the silence
    // above was the project's doing.
    now += CHIME_GAP_MS + 1;
    const ours = { ...item(7, "image", "Our shot"), createdAt: now, projectIds: ["p1"] };
    files.list.mockResolvedValue([ours, elsewhere, mine]);
    await reloadAndSettle();
    expect(play).toHaveBeenCalledTimes(1);
    clock.mockRestore();
  });

  it("lets a variant filed after its sibling's reload still arrive", async () => {
    let now = Date.now() + 120_000;
    const clock = vi.spyOn(Date, "now").mockImplementation(() => now);
    const mine = { ...item(1, "image", "A lighthouse"), projectIds: ["p1"] };
    files.list.mockResolvedValue([mine]);
    render(<StudioGalleryDesktop projectId="p1" />);
    await screen.findByRole("button", { name: "Open A lighthouse" });
    // On disk, not filed yet: not this media's.
    const variant = { ...item(6, "image", "Variant two"), createdAt: now, projectIds: [] };
    files.list.mockResolvedValue([variant, mine]);
    await reloadAndSettle();
    expect(play).not.toHaveBeenCalled();
    // Filed a moment later: it arrives now.
    now += CHIME_GAP_MS + 1;
    files.list.mockResolvedValue([{ ...variant, projectIds: ["p1"] }, mine]);
    await reloadAndSettle();
    expect(play).toHaveBeenCalledTimes(1);
    expect(card("Variant two")?.closest("figure")).toHaveAttribute("data-arrived", "true");
    clock.mockRestore();
  });
});
