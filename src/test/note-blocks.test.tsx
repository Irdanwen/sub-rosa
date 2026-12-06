import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { NotePreview } from "../components/note-editor/NotePreview";
import { noteAssetUrl } from "../lib/note-assets";

// The blocks past CommonMark, as a person meets them: drawn by their views in
// the real editor, and written back unchanged when the editor lets go. The
// converter itself is held by `note-markdown.test.ts`; this is the surface.

const PICTURE = "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.jpg";

const NOTE = [
  "# Site visit",
  "",
  "[[toc]]",
  "",
  "## Access",
  "",
  `![The north gate](note-asset:${PICTURE}){width=60%}`,
  "",
  "> [!WARNING]",
  "> The cabinet is not ours.",
  "",
  ":::columns",
  ":::column",
  "Ready",
  ":::",
  ":::column",
  "Missing",
  ":::",
  ":::",
  "",
  "<details>",
  "<summary>Full minutes</summary>",
  "",
  "One hour.",
  "",
  "</details>",
  "",
  "<!-- pagebreak -->",
  "",
  "<https://example.com/works>",
  "",
  "<http://example.com/plain>",
].join("\n");

function mount(markdown = NOTE, onChange = vi.fn()) {
  const view = render(<NotePreview noteId="note-1" markdown={markdown} onChange={onChange} />);
  const surface = view.container.querySelector(".note-preview") as HTMLElement;
  return { ...view, surface, onChange };
}

describe("the note blocks in the editor", () => {
  it("draws every block and writes the note back as it was", async () => {
    const { surface, onChange } = mount();
    await screen.findByText("The cabinet is not ours.");

    expect(surface.querySelector(".note-callout")?.getAttribute("data-kind")).toBe("warning");
    expect(screen.getByText("Warning")).toBeTruthy();
    expect(surface.querySelectorAll(".note-column")).toHaveLength(2);
    expect(screen.getByText("Full minutes")).toBeTruthy();
    expect(screen.getByText("Page break")).toBeTruthy();
    expect(screen.getByText("https://example.com/works")).toBeTruthy();

    surface.focus();
    fireEvent.focus(surface);
    surface.blur();
    fireEvent.blur(surface);
    expect(onChange).toHaveBeenLastCalledWith("note-1", NOTE);
  });

  it("loads a picture by its id from the app's own scheme, sized as the note says", async () => {
    const { surface } = mount();
    const image = (await screen.findByAltText("The north gate")) as HTMLImageElement;
    expect(image.getAttribute("src")).toBe(noteAssetUrl(PICTURE));
    expect(image.getAttribute("src")).toContain(`note-asset/${PICTURE}`);
    // The frame around the picture carries the width (its resize edges sit
    // on it); the caption keeps the whole line, which a phone needs.
    expect((image.closest(".note-image-frame") as HTMLElement).style.width).toBe("60%");
    expect((surface.querySelector(".note-image") as HTMLElement).style.width).toBe("");
  });

  it("says a picture is not here yet instead of showing a broken image", async () => {
    mount();
    const image = await screen.findByAltText("The north gate");
    fireEvent.error(image);
    expect(await screen.findByText("This image is not on this device yet")).toBeTruthy();
    expect(screen.getByText("It appears here once your devices have synced.")).toBeTruthy();
    expect(screen.getByRole("img", { name: "The north gate" })).toBeTruthy();
  });

  it("lists the note's headings in its table of contents", async () => {
    const { surface } = mount();
    await screen.findByText("Full minutes");
    const entries = [...surface.querySelectorAll(".note-toc-list button")].map(
      (entry) => entry.textContent,
    );
    expect(entries).toEqual(["Site visit", "Access"]);
  });

  it("says where headings will go when a note has none", async () => {
    mount("[[toc]]\n\nJust text.");
    expect(await screen.findByText("The headings you add appear here.")).toBeTruthy();
  });

  it("opens only a secure link from a card", async () => {
    mount();
    await screen.findByText("Full minutes");
    const buttons = screen.getAllByRole("button", { name: "Open link" }) as HTMLButtonElement[];
    expect(buttons).toHaveLength(2);
    expect(buttons[0].disabled).toBe(false);
    expect(buttons[1].disabled).toBe(true);
  });

  it("folds and unfolds a collapsible without touching the note", async () => {
    const { surface, onChange } = mount();
    await screen.findByText("Full minutes");
    const details = surface.querySelector(".note-details") as HTMLElement;
    expect(details.getAttribute("data-open")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Collapse" }));
    expect(details.getAttribute("data-open")).toBe("false");
    expect(onChange).not.toHaveBeenCalled();
  });
});
