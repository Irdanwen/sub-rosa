// Exporting a note (src/lib/note-export.ts, NoteExportMenu.tsx): the paper
// the file is laid out on, the words it prints in the reader's language,
// and what the menu says once the file is written.

import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { NoteExportMenu } from "../components/note-editor/NoteExportMenu";
import {
  exportLabels,
  exportNote,
  preferredPaper,
  regionPaper,
  setPreferredPaper,
} from "../lib/note-export";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

beforeEach(() => {
  mocks.invoke.mockReset();
  localStorage.clear();
});

describe("the paper", () => {
  it("is Letter where Letter is in the drawer, A4 everywhere else", () => {
    expect(regionPaper("en-US")).toBe("letter");
    expect(regionPaper("fr-CA")).toBe("letter");
    expect(regionPaper("es-MX")).toBe("letter");
    expect(regionPaper("en-GB")).toBe("a4");
    expect(regionPaper("fr-FR")).toBe("a4");
    expect(regionPaper("de")).toBe("a4");
    expect(regionPaper("not a locale")).toBe("a4");
  });

  it("is remembered once chosen", () => {
    setPreferredPaper("letter");
    expect(preferredPaper()).toBe("letter");
    setPreferredPaper("a4");
    expect(preferredPaper()).toBe("a4");
  });
});

describe("the request", () => {
  it("names the note, the format, the paper and the printed words", async () => {
    mocks.invoke.mockResolvedValue({ path: "/tmp/n.pdf", bytes: 3, shared: false });
    await exportNote("n1", "pdf", "letter");
    expect(mocks.invoke).toHaveBeenCalledWith("note_export_document", {
      request: { noteId: "n1", format: "pdf", paper: "letter", labels: exportLabels() },
    });
    expect(Object.keys(exportLabels()).sort()).toEqual(
      [
        "caution",
        "contents",
        "important",
        "missingImage",
        "note",
        "pendingImage",
        "tip",
        "warning",
      ].sort(),
    );
  });
});

describe("the menu", () => {
  it("offers the three formats and the paper, and says where the file went", async () => {
    const user = userEvent.setup();
    const onExport = vi.fn().mockResolvedValue({
      path: "/Users/me/Notes.pdf",
      bytes: 10,
      shared: false,
      missingCharacters: 0,
    });
    render(<NoteExportMenu onExport={onExport} />);
    await user.click(screen.getByRole("button", { name: "Export" }));
    expect(screen.getByRole("menuitem", { name: "Export as PDF" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "Export as Word document" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "Export as Markdown" })).toBeTruthy();
    await user.click(screen.getByRole("menuitemradio", { name: "US Letter" }));
    expect(preferredPaper()).toBe("letter");
    await user.click(screen.getByRole("menuitem", { name: "Export as PDF" }));
    expect(onExport).toHaveBeenCalledWith("pdf", "letter");
    expect(await screen.findByText("Saved to /Users/me/Notes.pdf")).toBeTruthy();
  });

  it("says when the PDF could not print every character, and offers Word", async () => {
    const user = userEvent.setup();
    const onExport = vi
      .fn()
      .mockResolvedValueOnce({ path: "/a.pdf", bytes: 10, shared: false, missingCharacters: 4 })
      .mockResolvedValueOnce({ path: "/a.docx", bytes: 10, shared: false, missingCharacters: 0 });
    render(<NoteExportMenu onExport={onExport} />);
    await user.click(screen.getByRole("button", { name: "Export" }));
    await user.click(screen.getByRole("menuitem", { name: "Export as PDF" }));
    expect(await screen.findByText(/4 characters have no font on this device/)).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Export as Word document" }));
    await waitFor(() => expect(onExport).toHaveBeenLastCalledWith("docx", expect.any(String)));
    expect(await screen.findByText("Saved to /a.docx")).toBeTruthy();
  });

  it("puts a failure in words", async () => {
    const user = userEvent.setup();
    const onExport = vi.fn().mockRejectedValue(new Error("The disk is full"));
    render(<NoteExportMenu onExport={onExport} />);
    await user.click(screen.getByRole("button", { name: "Export" }));
    await user.click(screen.getByRole("menuitem", { name: "Export as Word document" }));
    expect((await screen.findByRole("alert")).textContent).toContain("The disk is full");
  });

  it("is absent where the shell exports otherwise", () => {
    const { container } = render(<NoteExportMenu />);
    expect(container.innerHTML).toBe("");
  });
});
