// The note's exports, behind one button: a PDF to send, a Word file to keep
// working in, a Markdown file to keep. What is done once in a note's life
// does not need a permanent place next to what is done every time (reading,
// asking, sharing). The paper is chosen here too, remembered, A4 or Letter
// by the system's region until then. Rust writes the files (ADR-0176).

import { IconArrowDownWall } from "central-icons/IconArrowDownWall";
import { IconFilePdf } from "central-icons/IconFilePdf";
import { IconFileText } from "central-icons/IconFileText";
import { IconMarkdown } from "central-icons/IconMarkdown";
import { type ReactNode, useRef, useState } from "react";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";
import {
  type NoteExportFormat,
  type NoteExportResult,
  type PaperSize,
  preferredPaper,
  setPreferredPaper,
} from "../../lib/note-export";
import { Popover } from "../ui/Popover";
import { Spinner } from "../ui/Spinner";
import "../../styles/note-export.css";

type Outcome =
  | { kind: "saved"; path: string; missing: number }
  | { kind: "shared"; missing: number }
  | { kind: "failed"; message: string };

export function NoteExportMenu({
  onExport,
}: {
  /** Writes the note as `format` on `paper`; absent where the shell has its
   * own export (the phone's note menu). */
  onExport?: (format: NoteExportFormat, paper: PaperSize) => Promise<NoteExportResult>;
}) {
  const [open, setOpen] = useState(false);
  const [paper, setPaper] = useState<PaperSize>(preferredPaper);
  const [busy, setBusy] = useState<NoteExportFormat | null>(null);
  const [outcome, setOutcome] = useState<Outcome | null>(null);
  const anchor = useRef<HTMLButtonElement>(null);
  if (!onExport) return null;

  const items: { id: NoteExportFormat; label: string; icon: ReactNode }[] = [
    { id: "pdf", label: t("Export as PDF"), icon: <IconFilePdf /> },
    { id: "docx", label: t("Export as Word document"), icon: <IconFileText /> },
    { id: "markdown", label: t("Export as Markdown"), icon: <IconMarkdown /> },
  ];

  const run = async (format: NoteExportFormat) => {
    setBusy(format);
    setOutcome(null);
    try {
      const result = await onExport(format, paper);
      const missing = result.missingCharacters ?? 0;
      if (result.path) setOutcome({ kind: "saved", path: result.path, missing });
      else if (result.shared) setOutcome({ kind: "shared", missing });
    } catch (error) {
      setOutcome({ kind: "failed", message: messageFromError(error) });
    } finally {
      setBusy(null);
    }
  };

  const choosePaper = (next: PaperSize) => {
    setPaper(next);
    setPreferredPaper(next);
  };

  return (
    <>
      <button
        ref={anchor}
        type="button"
        className="note-header-actions ghost-icon-button note-export"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={t("Export")}
        title={t("Export")}
        onClick={() => {
          setOutcome(null);
          setOpen((current) => !current);
        }}
      >
        <IconArrowDownWall aria-hidden="true" />
      </button>
      <Popover
        anchorRef={anchor}
        open={open}
        onClose={() => setOpen(false)}
        label={t("Export")}
        role="menu"
        width={260}
      >
        <ul className="sidebar-create-menu">
          {items.map((item) => (
            <li key={item.id}>
              <button
                type="button"
                role="menuitem"
                className="sidebar-create-item"
                disabled={busy !== null}
                aria-busy={busy === item.id || undefined}
                onClick={() => void run(item.id)}
              >
                <span className="sidebar-nav-icon" aria-hidden>
                  {busy === item.id ? <Spinner aria-hidden /> : item.icon}
                </span>
                <span className="sidebar-nav-label">{item.label}</span>
              </button>
            </li>
          ))}
        </ul>
        <fieldset className="note-export-paper">
          <legend>{t("Paper size")}</legend>
          {(
            [
              ["a4", t("A4")],
              ["letter", t("US Letter")],
            ] as const
          ).map(([value, label]) => (
            <button
              key={value}
              type="button"
              role="menuitemradio"
              aria-checked={paper === value}
              className="note-export-paper-option"
              onClick={() => choosePaper(value)}
            >
              {label}
            </button>
          ))}
        </fieldset>
        {outcome ? <ExportOutcome outcome={outcome} onWord={() => void run("docx")} /> : null}
      </Popover>
    </>
  );
}

function ExportOutcome({ outcome, onWord }: { outcome: Outcome; onWord: () => void }) {
  if (outcome.kind === "failed") {
    return (
      <p className="note-export-outcome" role="alert" data-tone="destructive">
        {outcome.message}
      </p>
    );
  }
  return (
    <div className="note-export-outcome" role="status">
      <p>
        {outcome.kind === "saved"
          ? t("Saved to {path}", { path: outcome.path })
          : t("The file is ready to share.")}
      </p>
      {outcome.missing > 0 ? (
        <p data-tone="warning">
          {outcome.missing === 1
            ? t("One character is not in the PDF's fonts and prints as a question mark.")
            : t("{count} characters are not in the PDF's fonts and print as question marks.", {
                count: outcome.missing,
              })}{" "}
          <button type="button" className="note-export-word" onClick={onWord}>
            {t("Export as Word document")}
          </button>
        </p>
      ) : null}
    </div>
  );
}
