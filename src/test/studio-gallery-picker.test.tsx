import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { GalleryPicker } from "../components/studio/GalleryPicker";
import type { StudioArtifact } from "../lib/studio/types";

const IMAGE: StudioArtifact = {
  id: "shot.webp",
  kind: "image",
  path: "/gallery/shot.webp",
  fileName: "shot.webp",
  bytes: 2048,
  model: "qwen-image",
  prompt: "A rainy platform at dusk",
  createdAt: 0,
};

const artifacts = vi.hoisted(() => ({ list: vi.fn() }));
const media = vi.hoisted(() => ({ dataUrl: vi.fn() }));
const native = vi.hoisted(() => ({ invoke: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: native.invoke,
  convertFileSrc: (path: string) => `asset://${path}`,
}));

vi.mock("../lib/studio/artifacts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/artifacts")>()),
  artifactSrc: (artifact: { path: string }) => `asset://${artifact.path}`,
  listArtifacts: artifacts.list,
}));
vi.mock("../lib/artifact-media", () => ({
  artifactDataUrl: media.dataUrl,
  useArtifactThumbnail: () => null,
}));

function image(stem: string, prompt: string, extra: Partial<StudioArtifact> = {}): StudioArtifact {
  return {
    ...IMAGE,
    id: `${stem}.webp`,
    path: `/gallery/${stem}.webp`,
    fileName: `${stem}.webp`,
    prompt,
    ...extra,
  };
}

/** The library the native side would answer with: marks by file stem. */
function libraryWith(marks: { fileId: string; favorite?: boolean; hidden?: boolean }[]) {
  native.invoke.mockImplementation(async (command: string) => {
    if (command === "studio_library_list") {
      return {
        collections: [],
        marks: marks.map((mark) => ({
          id: `mark-${mark.fileId}`,
          collectionId: null,
          favorite: false,
          hidden: false,
          ...mark,
        })),
      };
    }
    if (command === "list_bible_entries") return [];
    return undefined;
  });
}

describe("picking from the gallery", () => {
  beforeEach(() => {
    native.invoke.mockReset();
    libraryWith([]);
    artifacts.list.mockReset();
    media.dataUrl.mockReset();
    media.dataUrl.mockResolvedValue("data:image/webp;base64,bytes");
  });

  it("offers the images already produced and hands one back as a data URI", async () => {
    artifacts.list.mockResolvedValue([IMAGE]);
    const onPick = vi.fn();
    const onClose = vi.fn();
    render(<GalleryPicker onPick={onPick} onClose={onClose} />);

    const cell = await screen.findByRole("button", { name: "A rainy platform at dusk" });
    await userEvent.click(cell);

    await waitFor(() => expect(onPick).toHaveBeenCalled());
    // Read through the media loader, so a webp is not mislabelled as a PNG the
    // way a hand-built data URI prefix would.
    // The third argument is the bible entry a pick came from, and there is
    // none here: this one came out of the plain gallery.
    expect(onPick).toHaveBeenCalledWith("data:image/webp;base64,bytes", IMAGE, undefined);
    expect(onClose).toHaveBeenCalled();
  });

  it("only offers the requested kinds, whatever else is in the gallery", async () => {
    const clip: StudioArtifact = {
      ...IMAGE,
      id: "clip.mp4",
      kind: "video",
      path: "/gallery/clip.mp4",
      fileName: "clip.mp4",
      prompt: "A tracking shot",
    };
    artifacts.list.mockResolvedValue([IMAGE, clip]);
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);

    await screen.findByRole("button", { name: "A rainy platform at dusk" });
    expect(screen.queryByRole("button", { name: /A tracking shot/ })).toBeNull();
  });

  it("says the gallery is empty rather than showing a blank sheet", async () => {
    artifacts.list.mockResolvedValue([]);
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);

    expect(await screen.findByText(/Nothing here yet/)).toBeTruthy();
  });

  it("stays open and says so when the file cannot be read", async () => {
    artifacts.list.mockResolvedValue([IMAGE]);
    media.dataUrl.mockRejectedValue(new Error("gone"));
    const onPick = vi.fn();
    const onClose = vi.fn();
    render(<GalleryPicker onPick={onPick} onClose={onClose} />);

    await userEvent.click(await screen.findByRole("button", { name: "A rainy platform at dusk" }));

    expect(await screen.findByText("Couldn't read that item from the gallery.")).toBeTruthy();
    expect(onPick).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });
});

describe("choosing in the picker", () => {
  beforeEach(() => {
    native.invoke.mockReset();
    artifacts.list.mockReset();
    media.dataUrl.mockReset();
    media.dataUrl.mockResolvedValue("data:image/webp;base64,bytes");
  });

  it("is titled in the reader's words when the caller gives no title", async () => {
    libraryWith([]);
    artifacts.list.mockResolvedValue([IMAGE]);
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);
    expect(await screen.findByRole("dialog", { name: "Choose from the gallery" })).toBeTruthy();
    expect(screen.getByText("Pick an image you have already produced.")).toBeTruthy();
  });

  it("names an untitled file by its day, never by its file name", async () => {
    libraryWith([]);
    artifacts.list.mockResolvedValue([image("0192f1a0", "", { createdAt: Date.now() })]);
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);
    expect(await screen.findByRole("button", { name: "Untitled · Today" })).toBeTruthy();
    expect(screen.queryByText(/0192f1a0/)).toBeNull();
  });

  it("offers a kind filter only when the slot takes more than one kind", async () => {
    libraryWith([]);
    const clip = { ...image("clip", "A tracking shot"), kind: "video" as const };
    artifacts.list.mockResolvedValue([IMAGE, clip]);
    const { unmount } = render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);
    await screen.findByRole("button", { name: "A rainy platform at dusk" });
    expect(screen.queryByRole("radio", { name: "Videos" })).toBeNull();
    unmount();

    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} kinds={["image", "video"]} />);
    // A clip says what it is: its play mark is only drawn.
    await screen.findByRole("button", { name: "A tracking shot (video)" });
    await userEvent.click(screen.getByText("Videos"));
    expect(screen.queryByRole("button", { name: "A rainy platform at dusk" })).toBeNull();
    expect(screen.getByRole("button", { name: "A tracking shot (video)" })).toBeTruthy();
  });

  it("narrows to favourites and leaves hidden files out", async () => {
    libraryWith([
      { fileId: "kept", favorite: true },
      { fileId: "gone", hidden: true },
    ]);
    artifacts.list.mockResolvedValue([
      IMAGE,
      image("kept", "A kept frame"),
      image("gone", "A hidden frame"),
    ]);
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);
    await screen.findByRole("button", { name: "A kept frame" });
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "A hidden frame" })).toBeNull(),
    );

    await userEvent.click(screen.getByText("Favorites"));
    expect(screen.getByRole("button", { name: "A kept frame" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "A rainy platform at dusk" })).toBeNull();
  });

  it("says when there are no favourites, and leads back to everything", async () => {
    libraryWith([]);
    artifacts.list.mockResolvedValue([IMAGE]);
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);
    await screen.findByRole("button", { name: "A rainy platform at dusk" });
    await userEvent.click(screen.getByText("Favorites"));
    expect(screen.getByText("No favorites yet.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Show all" }));
    expect(screen.getByRole("button", { name: "A rainy platform at dusk" })).toBeTruthy();
  });

  it("searches, and clears a search that found nothing", async () => {
    libraryWith([]);
    artifacts.list.mockResolvedValue([IMAGE, image("lemons", "Still life with lemons")]);
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);
    const search = await screen.findByRole("searchbox", { name: "Search the gallery" });
    // The search takes the focus, so typing starts the search at once.
    await waitFor(() => expect(document.activeElement).toBe(search));

    await userEvent.type(search, "lemon");
    expect(screen.getByRole("button", { name: "Still life with lemons" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "A rainy platform at dusk" })).toBeNull();

    await userEvent.type(search, "zzz");
    expect(screen.getByText("Nothing matches that search.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Clear search" }));
    expect(screen.getByRole("button", { name: "A rainy platform at dusk" })).toBeTruthy();
  });

  it("moves between tiles with the arrows, one tab stop for the grid, and picks with Enter", async () => {
    libraryWith([]);
    // Two rows of three, laid out by hand: jsdom has no layout.
    const items = Array.from({ length: 6 }, (_, n) => image(`t${n}`, `Tile ${n}`));
    artifacts.list.mockResolvedValue(items);
    const onPick = vi.fn();
    render(<GalleryPicker onPick={onPick} onClose={vi.fn()} />);
    await screen.findByRole("button", { name: "Tile 0" });
    const tiles = items.map((_, n) => screen.getByRole("button", { name: `Tile ${n}` }));
    tiles.forEach((tile, n) => {
      const left = (n % 3) * 140;
      const top = Math.floor(n / 3) * 140;
      tile.getBoundingClientRect = () =>
        ({ left, top, width: 132, height: 132, right: left + 132, bottom: top + 132 }) as DOMRect;
    });

    expect(tiles.map((tile) => tile.tabIndex)).toEqual([0, -1, -1, -1, -1, -1]);
    tiles[0].focus();
    fireEvent.keyDown(tiles[0], { key: "ArrowRight" });
    expect(document.activeElement).toBe(tiles[1]);
    fireEvent.keyDown(tiles[1], { key: "ArrowDown" });
    expect(document.activeElement).toBe(tiles[4]);
    fireEvent.keyDown(tiles[4], { key: "ArrowDown" });
    expect(document.activeElement).toBe(tiles[4]);
    fireEvent.keyDown(tiles[4], { key: "ArrowUp" });
    expect(document.activeElement).toBe(tiles[1]);
    fireEvent.keyDown(tiles[1], { key: "End" });
    expect(document.activeElement).toBe(tiles[5]);
    // The tab stop follows the focus, so Tab out and back returns here.
    expect(tiles[5].tabIndex).toBe(0);
    expect(tiles[0].tabIndex).toBe(-1);

    await userEvent.keyboard("{Enter}");
    await waitFor(() =>
      expect(onPick).toHaveBeenCalledWith("data:image/webp;base64,bytes", items[5], undefined),
    );
  });

  it("says when the gallery cannot be listed, and tries again", async () => {
    libraryWith([]);
    artifacts.list.mockRejectedValueOnce(new Error("disk")).mockResolvedValue([IMAGE]);
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);
    expect(await screen.findByText("Couldn't open the gallery.")).toBeTruthy();
    expect(screen.queryByText(/Nothing here yet/)).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("button", { name: "A rainy platform at dusk" })).toBeTruthy();
  });

  it("shows everything, and offers no favourites, when the marks cannot be read", async () => {
    native.invoke.mockImplementation(async (command: string) => {
      if (command === "studio_library_list") throw new Error("db");
      return [];
    });
    artifacts.list.mockResolvedValue([IMAGE]);
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);
    await screen.findByRole("button", { name: "A rainy platform at dusk" });
    expect(screen.queryByText("Favorites")).toBeNull();
  });

  it("says so when everything is hidden, rather than that the gallery is empty", async () => {
    libraryWith([{ fileId: "shot", hidden: true }]);
    artifacts.list.mockResolvedValue([IMAGE]);
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);
    expect(await screen.findByText("Everything here is hidden in the gallery.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Show all" })).toBeNull();
  });

  it("closes on Escape", async () => {
    libraryWith([]);
    artifacts.list.mockResolvedValue([IMAGE]);
    const onClose = vi.fn();
    render(<GalleryPicker onPick={vi.fn()} onClose={onClose} />);
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByRole("button", { name: "A rainy platform at dusk" });
    await userEvent.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalled();
  });
});
