import { useEffect, useRef, useState } from "react";
import { canHostTerminal } from "../../../lib/code/terminal";

/**
 * A file in CodeMirror 6 (lot C2.6): read, with small changes possible
 * (history, ⌘S saves). Loaded on first use. In the unit tests' DOM, a plain
 * text area stands in, so the saving path is the same.
 */

type Modules = [
  typeof import("@codemirror/view"),
  typeof import("@codemirror/state"),
  typeof import("@codemirror/commands"),
];
let loading: Promise<Modules> | null = null;

function loadEditor(): Promise<Modules> {
  loading ??= Promise.all([
    import("@codemirror/view"),
    import("@codemirror/state"),
    import("@codemirror/commands"),
  ]);
  return loading;
}

export type ViewerHandle = { line: () => number };

export function FileViewer({
  text,
  line,
  onChange,
  onSave,
  handle,
  label,
}: {
  text: string;
  line?: number;
  onChange: (text: string) => void;
  onSave: () => void;
  handle: React.MutableRefObject<ViewerHandle | null>;
  label: string;
}) {
  const host = useRef<HTMLDivElement>(null);
  const [mounted, setMounted] = useState(false);
  const save = useRef(onSave);
  save.current = onSave;
  const change = useRef(onChange);
  change.current = onChange;

  useEffect(() => {
    if (!canHostTerminal() || !host.current) return;
    let disposed = false;
    let destroy: (() => void) | undefined;
    void loadEditor().then(([view, state, commands]) => {
      if (disposed || !host.current) return;
      const editor = new view.EditorView({
        parent: host.current,
        state: state.EditorState.create({
          doc: text,
          extensions: [
            view.lineNumbers(),
            view.highlightActiveLine(),
            view.drawSelection(),
            commands.history(),
            view.keymap.of([
              {
                key: "Mod-s",
                preventDefault: true,
                run: () => {
                  save.current();
                  return true;
                },
              },
              ...commands.defaultKeymap,
              ...commands.historyKeymap,
            ]),
            view.EditorView.contentAttributes.of({ "aria-label": label }),
            view.EditorView.updateListener.of((update) => {
              if (update.docChanged) change.current(update.state.doc.toString());
            }),
          ],
        }),
      });
      if (line && line > 0 && line <= editor.state.doc.lines) {
        const at = editor.state.doc.line(line).from;
        editor.dispatch({
          selection: { anchor: at },
          effects: view.EditorView.scrollIntoView(at, { y: "center" }),
        });
      }
      handle.current = {
        line: () => editor.state.doc.lineAt(editor.state.selection.main.head).number,
      };
      setMounted(true);
      destroy = () => editor.destroy();
    });
    return () => {
      disposed = true;
      destroy?.();
      handle.current = null;
      setMounted(false);
    };
    // The editor is made once per file shown; its own state holds the edits.
    // biome-ignore lint/correctness/useExhaustiveDependencies: text and line seed it once
  }, [label]);

  return (
    <div className="code-viewer" data-mounted={mounted ? "true" : undefined}>
      <div ref={host} className="code-viewer-host" />
      {mounted ? null : (
        <textarea
          className="code-viewer-plain"
          aria-label={label}
          defaultValue={text}
          onChange={(event) => change.current(event.target.value)}
        />
      )}
    </div>
  );
}
