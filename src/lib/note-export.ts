import { invoke } from "@tauri-apps/api/core";
import { t } from "./i18n";

/**
 * A note as a file: Markdown, PDF or Word (ADR-0176).
 *
 * Rust reads the note from the database, lays the PDF out itself and writes
 * the Word file, then hands the bytes to the native save dialog (desktop) or
 * the share sheet (phone): no path crosses IPC. What the webview adds is
 * what only it knows: the paper the person prefers, and the words the file
 * prints that the note does not hold, in the reader's language.
 */

export type NoteExportFormat = "pdf" | "docx" | "markdown";
export type PaperSize = "a4" | "letter";

export type NoteExportResult = {
  /** Where the desktop saved it; null when the dialog was dismissed, and on
   * the phone, where the share sheet takes it. */
  path?: string | null;
  bytes: number;
  shared: boolean;
  /** Characters no font on this device holds (printed as empty boxes). */
  missingCharacters?: number;
};

const PAPER_KEY = "os-june:note-export-paper";

/** Where US Letter is the paper in the drawer; A4 everywhere else. */
const LETTER_REGIONS = new Set([
  "US",
  "CA",
  "MX",
  "PH",
  "CL",
  "CO",
  "VE",
  "CR",
  "GT",
  "PA",
  "DO",
  "PR",
  "SV",
  "NI",
  "HN",
]);

/** The region's paper, read from the system locale. */
export function regionPaper(locale?: string): PaperSize {
  try {
    const tag = locale ?? Intl.DateTimeFormat().resolvedOptions().locale;
    const region = new Intl.Locale(tag).maximize().region;
    return region && LETTER_REGIONS.has(region) ? "letter" : "a4";
  } catch {
    return "a4";
  }
}

export function preferredPaper(): PaperSize {
  try {
    const stored = localStorage.getItem(PAPER_KEY);
    if (stored === "a4" || stored === "letter") return stored;
  } catch {
    // Storage refused: the region decides.
  }
  return regionPaper();
}

export function setPreferredPaper(paper: PaperSize) {
  try {
    localStorage.setItem(PAPER_KEY, paper);
  } catch {
    // Not remembered; the choice still applies to this export.
  }
}

/** The words the file prints, as the note editor shows them. */
export function exportLabels() {
  return {
    contents: t("Contents"),
    note: t("Info"),
    tip: t("Tip"),
    important: t("Important"),
    warning: t("Warning"),
    caution: t("Caution"),
    missingImage: t("This image is not on this device yet"),
    pendingImage: t("This image is still being made"),
  };
}

export function exportNote(
  noteId: string,
  format: NoteExportFormat,
  paper: PaperSize = preferredPaper(),
): Promise<NoteExportResult> {
  return invoke<NoteExportResult>("note_export_document", {
    request: { noteId, format, paper, labels: exportLabels() },
  });
}
