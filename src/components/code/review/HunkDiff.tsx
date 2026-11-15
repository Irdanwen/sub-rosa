import { useEffect, useRef, useState } from "react";
import { type DiffHunk, hunkSide } from "../../../lib/code/hunks";

/**
 * One hunk drawn by `@codemirror/merge` (MIT, lot C2.2): the new side with
 * the old one folded in, words that changed marked inside their lines, the
 * new file's line numbers in the gutter. It only reads. CodeMirror is loaded
 * on the first hunk shown, so the chat's bundle does not carry it; until
 * then, and in the unit tests' DOM, the hunk is a plain coloured block.
 */

type Modules = [
  typeof import("@codemirror/merge"),
  typeof import("@codemirror/view"),
  typeof import("@codemirror/state"),
];
let loading: Promise<Modules> | null = null;

function loadCodeMirror(): Promise<Modules> {
  loading ??= Promise.all([
    import("@codemirror/merge"),
    import("@codemirror/view"),
    import("@codemirror/state"),
  ]);
  return loading;
}

function canHostEditor(): boolean {
  return import.meta.env.MODE !== "test" && typeof window.matchMedia === "function";
}

function PlainHunk({ hunk }: { hunk: DiffHunk }) {
  return (
    <pre className="code-hunk-plain">
      {hunk.lines.map((line, index) => (
        // A hunk never reorders: a line's position is its identity.
        // biome-ignore lint/suspicious/noArrayIndexKey: static text
        <span key={index} data-kind={line.kind}>
          {line.kind === "add"
            ? "+"
            : line.kind === "remove"
              ? "-"
              : line.kind === "note"
                ? ""
                : " "}
          {line.text || " "}
        </span>
      ))}
    </pre>
  );
}

export function HunkDiff({ hunk }: { hunk: DiffHunk }) {
  const host = useRef<HTMLDivElement>(null);
  const [mounted, setMounted] = useState(false);

  useEffect(() => {
    if (!canHostEditor() || !host.current) return;
    let disposed = false;
    let destroy: (() => void) | undefined;
    void loadCodeMirror()
      .then(([merge, view, state]) => {
        if (disposed || !host.current) return;
        const editor = new view.EditorView({
          parent: host.current,
          state: state.EditorState.create({
            doc: hunkSide(hunk, "new"),
            extensions: [
              state.EditorState.readOnly.of(true),
              view.EditorView.editable.of(false),
              view.lineNumbers({
                formatNumber: (line) => String(line + Math.max(hunk.newStart, 1) - 1),
              }),
              merge.unifiedMergeView({
                original: hunkSide(hunk, "old"),
                mergeControls: false,
                highlightChanges: true,
                gutter: true,
                syntaxHighlightDeletions: false,
              }),
            ],
          }),
        });
        setMounted(true);
        destroy = () => editor.destroy();
      })
      .catch(() => {
        // The plain block stays.
      });
    return () => {
      disposed = true;
      destroy?.();
      setMounted(false);
    };
  }, [hunk]);

  return (
    <div className="code-hunk-diff" data-mounted={mounted ? "true" : undefined}>
      <div ref={host} className="code-hunk-view" />
      {mounted ? null : <PlainHunk hunk={hunk} />}
    </div>
  );
}
