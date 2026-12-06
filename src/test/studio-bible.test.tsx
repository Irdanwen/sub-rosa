import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { BibleStudio } from "../components/studio/BibleStudio";
import { ProjectBible } from "../components/studio/ProjectBible";
import { GalleryPicker } from "../components/studio/GalleryPicker";
import type { BibleEntry } from "../lib/studio/bible";
import type { ProjectBibleEntry } from "../lib/studio/projects";
import type { MediaCatalog, StudioArtifact } from "../lib/studio/types";

const hoisted = vi.hoisted(() => ({
  invoke: vi.fn(),
  generateImages: vi.fn(),
  listArtifacts: vi.fn(),
  artifactDataUrl: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: hoisted.invoke }));
// The bible watches its queued auditions (durable speech jobs).
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));
vi.mock("../lib/studio/generate-image", () => ({ generateImages: hoisted.generateImages }));
vi.mock("../lib/artifact-media", () => ({ artifactDataUrl: hoisted.artifactDataUrl }));
vi.mock("../lib/studio/artifacts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/artifacts")>()),
  artifactSrc: (artifact: { path: string }) => `asset://${artifact.path}`,
  listArtifacts: hoisted.listArtifacts,
  saveArtifactFromBase64: vi.fn(async () => ({ id: "drawn.png", fileName: "drawn.png" })),
}));

function artifact(id: string, kind: StudioArtifact["kind"] = "image"): StudioArtifact {
  return {
    id,
    kind,
    path: `/gallery/${id}`,
    fileName: id,
    bytes: 1,
    model: "m",
    prompt: `prompt ${id}`,
    createdAt: 1,
  };
}

function entry(over: Partial<BibleEntry> = {}): BibleEntry {
  return {
    id: "e1",
    kind: "character",
    name: "Nera",
    traits: "green coat",
    note: "",
    refs: [
      {
        id: "r1",
        entryId: "e1",
        artifactId: "nera.png",
        role: "portrait",
        label: "",
        ordinal: 0,
      },
      {
        id: "r2",
        entryId: "e1",
        artifactId: "nera-side.png",
        role: "profile",
        label: "",
        ordinal: 1,
      },
    ],
    createdAt: "",
    updatedAt: "",
    ...over,
  };
}

const catalog = {
  backend: "carpe-diem",
  models: [{ id: "draws", name: "Draws", mediaType: "image", offline: false, costCredits: 2 }],
} as unknown as MediaCatalog;

beforeEach(() => {
  hoisted.invoke.mockReset();
  hoisted.listArtifacts
    .mockReset()
    .mockResolvedValue([artifact("nera.png"), artifact("other.png")]);
  hoisted.artifactDataUrl.mockReset().mockResolvedValue("data:image/png;base64,AA");
  hoisted.generateImages.mockReset().mockResolvedValue(["AAAA"]);
});

describe("the bible panel", () => {
  it("shows an entry, its traits, and the order its references will be sent in", async () => {
    hoisted.invoke.mockImplementation(async (command: string) =>
      command === "list_bible_entries" ? [entry()] : undefined,
    );
    render(<BibleStudio catalog={catalog} />);

    expect(await screen.findByText("Nera")).toBeInTheDocument();
    expect(screen.getByText("green coat")).toBeInTheDocument();
    // The order is the contract: the first image is the identity anchor.
    const roles = screen.getAllByText(/Portrait|Profile/).map((node) => node.textContent);
    expect(roles).toEqual(["Portrait", "Profile"]);
  });

  it("reports a reference whose file the gallery no longer has, rather than repairing it", async () => {
    // The gallery is reconciled against the disk and its index is capped, so a
    // pointer can legitimately aim at nothing. Deleting it on the user's behalf
    // would throw away the only record that the angle ever existed.
    hoisted.invoke.mockImplementation(async (command: string) =>
      command === "list_bible_entries" ? [entry()] : undefined,
    );
    hoisted.listArtifacts.mockResolvedValue([artifact("nera.png")]);
    render(<BibleStudio catalog={catalog} />);
    expect(
      await screen.findByText(/1 reference points at a file that is no longer in your gallery/),
    ).toBeInTheDocument();
  });

  it("says what a bible is for, and where a film actually gets made", async () => {
    // Somebody who has just named a cast has no reason to know that the next
    // step is a note, or that the button using it lives three tabs away.
    const onMakeAFilm = vi.fn();
    hoisted.invoke.mockImplementation(async (command: string) =>
      command === "list_bible_entries" ? [entry()] : undefined,
    );
    render(<BibleStudio catalog={catalog} onMakeAFilm={onMakeAFilm} />);

    expect(await screen.findByText(/Now write the film as a note/)).toBeInTheDocument();
    // And the reason the names matter, said before it costs anything.
    expect(screen.getByText(/exactly what you called them here/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Make a film from a note" }));
    expect(onMakeAFilm).toHaveBeenCalledTimes(1);
  });

  it("draws a reference instead of sending the user to find one", async () => {
    // The cold start: a character's face used to have to exist before the
    // character did, and nothing said so.
    hoisted.invoke.mockImplementation(async (command: string) =>
      command === "list_bible_entries" ? [entry({ refs: [] })] : "ref-1",
    );
    render(<BibleStudio catalog={catalog} />);

    fireEvent.click(await screen.findByRole("button", { name: /Draw a reference for Nera/ }));
    fireEvent.click(await screen.findByRole("option", { name: "Portrait" }));

    await waitFor(() => expect(hoisted.generateImages).toHaveBeenCalledTimes(1));
    // Drawn from the same sentence the shots will carry.
    const [, body] = hoisted.generateImages.mock.calls[0] as [string, { prompt: string }];
    expect(body.prompt).toContain("green coat");
    await waitFor(() =>
      expect(hoisted.invoke).toHaveBeenCalledWith(
        "add_bible_ref",
        expect.objectContaining({
          request: expect.objectContaining({ artifactId: "drawn.png", role: "portrait" }),
        }),
      ),
    );
  });

  it("redrawing replaces the one you did not like, and only once the new one exists", async () => {
    // "I do not like this" is a different gesture from "here is another
    // angle", and drawing twice used to be read as the second.
    hoisted.invoke.mockImplementation(async (command: string) =>
      command === "list_bible_entries" ? [entry()] : "ref-new",
    );
    render(<BibleStudio catalog={catalog} />);
    fireEvent.click(await screen.findByRole("button", { name: /Redraw Nera reference 1/ }));

    await waitFor(() => expect(hoisted.generateImages).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(hoisted.invoke).toHaveBeenCalledWith("remove_bible_ref", { id: "r1" }),
    );
    const order = hoisted.invoke.mock.calls.map(([command]) => command);
    expect(order.indexOf("add_bible_ref")).toBeLessThan(order.indexOf("remove_bible_ref"));
  });

  it("refuses to save something with no name", async () => {
    hoisted.invoke.mockResolvedValue([]);
    render(<BibleStudio catalog={catalog} />);
    const button = await screen.findByRole("button", { name: "Add to the bible" });
    expect(button).toBeDisabled();
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Nera" } });
    expect(button).toBeEnabled();
    fireEvent.click(button);
    await waitFor(() =>
      expect(hoisted.invoke).toHaveBeenCalledWith(
        "save_bible_entry",
        expect.objectContaining({ request: expect.objectContaining({ name: "Nera" }) }),
      ),
    );
  });
});

describe("a film's bible", () => {
  it("names repeated additions distinctly and blocks a case-insensitive collision", async () => {
    hoisted.invoke.mockImplementation(async (command: string) =>
      command === "list_bible_entries" ? [] : undefined,
    );
    function FilmBible() {
      const [entries, setEntries] = useState<ProjectBibleEntry[]>([]);
      return (
        <ProjectBible
          entries={entries}
          onChange={setEntries}
          artifacts={[]}
          catalog={catalog}
          onArtifact={() => undefined}
          onGenerate={() => undefined}
          busy={false}
        />
      );
    }
    render(<FilmBible />);
    fireEvent.click(screen.getByRole("button", { name: "Add an entry" }));
    fireEvent.click(screen.getByRole("button", { name: "Add an entry" }));
    expect(screen.getByText("New character")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue("New character (2)");
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), {
      target: { value: " NEW CHARACTER " },
    });
    expect(screen.getByRole("alert")).toHaveTextContent("Give each bible entry a different name.");
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue(" NEW CHARACTER ");
    fireEvent.blur(screen.getByRole("textbox", { name: "Name" }));
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue("New character (2)");

    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), {
      target: { value: "   " },
    });
    expect(screen.getByRole("alert")).toHaveTextContent("Give this one a name.");
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue("   ");
    expect(screen.getByText("New character (2)")).toBeInTheDocument();
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), {
      target: { value: "Morgan" },
    });
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue("Morgan");
    fireEvent.blur(screen.getByRole("textbox", { name: "Name" }));
  });
});

describe("auditioning a voice", () => {
  it("is offered for a character once the account has a voice to try", async () => {
    // A voice is chosen on how it handles a beat, so every take says the same
    // line. The takes are ordinary gallery artifacts, not a special case: the
    // one kept becomes the character's donor, the others can be deleted.
    hoisted.invoke.mockImplementation(async (command: string) =>
      command === "list_bible_entries" ? [entry({ refs: [] })] : "new-ref",
    );
    render(
      <BibleStudio
        catalog={
          {
            backend: "carpe-diem",
            models: [
              {
                id: "tts-1",
                name: "TTS",
                mediaType: "tts",
                offline: false,
                voices: ["ash", "sage"],
              },
            ],
          } as unknown as MediaCatalog
        }
      />,
    );
    expect(await screen.findByRole("button", { name: "Audition voices" })).toBeEnabled();
  });

  it("offers no audition for a location, which has no voice", async () => {
    hoisted.invoke.mockImplementation(async (command: string) =>
      command === "list_bible_entries"
        ? [entry({ kind: "location", name: "The alley", refs: [] })]
        : undefined,
    );
    render(<BibleStudio catalog={catalog} />);
    expect(await screen.findByText("The alley")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Audition voices" })).not.toBeInTheDocument();
  });
});

describe("the gallery picker", () => {
  it("offers the bible above the raw gallery, so a slot is filled from a name", async () => {
    hoisted.invoke.mockImplementation(async (command: string) =>
      command === "list_bible_entries" ? [entry()] : undefined,
    );
    const onPick = vi.fn();
    render(<GalleryPicker onPick={onPick} onClose={vi.fn()} />);

    expect(await screen.findByText("Nera")).toBeInTheDocument();
    expect(screen.getByText("Everything else")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Nera, Portrait" }));
    // The entry travels with the picture: that third argument is what lets a
    // slot carry a character's invariant traits along with their face.
    await waitFor(() =>
      expect(onPick).toHaveBeenCalledWith(
        "data:image/png;base64,AA",
        expect.objectContaining({ id: "nera.png" }),
        expect.objectContaining({ name: "Nera", traits: "green coat" }),
      ),
    );
  });

  it("still offers a reference hidden in the gallery: hiding it must not drop the character", async () => {
    hoisted.invoke.mockImplementation(async (command: string) => {
      if (command === "list_bible_entries") return [entry()];
      if (command === "studio_library_list") {
        return {
          collections: [],
          marks: [{ id: "m", fileId: "nera", collectionId: null, favorite: false, hidden: true }],
        };
      }
      return undefined;
    });
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);
    expect(await screen.findByRole("button", { name: "Nera, Portrait" })).toBeInTheDocument();
  });

  it("does not offer a bible reference whose file is gone", async () => {
    // Reporting it belongs on the Bible tab, where it can be fixed. In the
    // middle of somebody's shot it would just be a tile that does not work.
    hoisted.invoke.mockImplementation(async (command: string) =>
      command === "list_bible_entries" ? [entry()] : undefined,
    );
    hoisted.listArtifacts.mockResolvedValue([artifact("other.png")]);
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} />);
    await waitFor(() => expect(hoisted.listArtifacts).toHaveBeenCalled());
    expect(screen.queryByText("Everything else")).not.toBeInTheDocument();
  });

  it("can be told to leave the bible out, so attaching to it is not recursive", async () => {
    render(<GalleryPicker onPick={vi.fn()} onClose={vi.fn()} offerBible={false} />);
    await waitFor(() => expect(hoisted.listArtifacts).toHaveBeenCalled());
    expect(hoisted.invoke).not.toHaveBeenCalledWith("list_bible_entries");
  });
});
