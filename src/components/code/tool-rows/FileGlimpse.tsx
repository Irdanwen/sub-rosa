import { useEffect, useRef, useState } from "react";
import { resolveInFolder, useActiveCodeFolder } from "../../../lib/code/tool-rows";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import { hermesBridgeFileText } from "../../../lib/tauri";

/** Lines shown around a single line asked for. */
const AROUND = 6;
/** The most lines a glimpse shows. */
const MAX_LINES = 400;

/**
 * A file's lines under a tool row (lot C2.1): what a read read, or where a
 * search found something. It reads the file now, through the app's confined
 * read (`hermes_bridge_file_text`), so it shows the file as it is, which the
 * header says. The full viewer comes with lot C2.6.
 */
export function FileGlimpse({
  path,
  start,
  end,
  onClose,
}: {
  path: string;
  start?: number;
  end?: number;
  onClose: () => void;
}) {
  const folder = useActiveCodeFolder();
  const [state, setState] = useState<
    { kind: "loading" } | { kind: "shown"; lines: string[] } | { kind: "failed"; message: string }
  >({ kind: "loading" });
  const target = useRef<HTMLSpanElement>(null);
  const resolved = resolveInFolder(folder, path);

  useEffect(() => {
    if (!resolved) {
      setState({ kind: "failed", message: t("This file is outside the working folder.") });
      return;
    }
    let live = true;
    setState({ kind: "loading" });
    void hermesBridgeFileText(resolved)
      .then((text) => {
        if (!live) return;
        if (text === null) {
          setState({ kind: "failed", message: t("This file cannot be shown as text.") });
        } else {
          setState({ kind: "shown", lines: text.replace(/\n$/, "").split("\n") });
        }
      })
      .catch((cause) => live && setState({ kind: "failed", message: messageFromError(cause) }));
    return () => {
      live = false;
    };
  }, [resolved]);

  useEffect(() => {
    if (state.kind === "shown") target.current?.scrollIntoView?.({ block: "nearest" });
  }, [state]);

  const first = Math.max(1, start ? (end ? start : start - AROUND) : 1);
  const last = end ?? (start ? start + AROUND : first + MAX_LINES - 1);
  return (
    <div className="code-glimpse">
      <div className="code-glimpse-head">
        <span className="code-glimpse-path">{path}</span>
        <span className="code-glimpse-note">{t("As the file is now")}</span>
        <button type="button" className="code-glimpse-close" onClick={onClose}>
          {t("Close")}
        </button>
      </div>
      {state.kind === "loading" ? <p className="code-tool-note">{t("Reading the file")}</p> : null}
      {state.kind === "failed" ? (
        <p className="code-tool-note" role="alert">
          {state.message}
        </p>
      ) : null}
      {state.kind === "shown" ? (
        <pre className="code-glimpse-lines">
          {state.lines
            .slice(first - 1, Math.min(last, first - 1 + MAX_LINES))
            .map((line, index) => {
              const number = first + index;
              const marked = start !== undefined && number >= start && number <= (end ?? start);
              return (
                <span
                  key={number}
                  ref={number === start ? target : undefined}
                  className="code-glimpse-line"
                  data-marked={marked ? "true" : undefined}
                >
                  <span className="code-glimpse-number">{number}</span>
                  {line || " "}
                </span>
              );
            })}
        </pre>
      ) : null}
    </div>
  );
}
