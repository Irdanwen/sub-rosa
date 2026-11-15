import "../../../styles/code-files.css";
import { IconArrowRotateClockwise } from "central-icons/IconArrowRotateClockwise";
import { useCallback, useEffect, useRef, useState } from "react";
import { useDock } from "../../../lib/code/dock";
import {
  codeEditors,
  type DetectedEditor,
  type EditorId,
  folderTree,
  openInEditor,
  saveCodeFile,
  type TreeNode,
} from "../../../lib/code/files";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import { hermesBridgeFileText } from "../../../lib/tauri";
import { FileViewer, type ViewerHandle } from "./FileViewer";

/*
 * The working folder in the dock (lot C2.6): a light tree, a viewer where a
 * small change can be made and saved, and "Open in your editor" at the
 * line the cursor is on (VS Code, Cursor, Zed or Xcode, those found on this
 * computer). Not an editor of its own: the person has one.
 */

/** Opens a file in the person's editor, from anywhere (⌘O, lot C2.7). */
let openCurrent: (() => void) | null = null;

export function openCurrentFileInEditor(): boolean {
  if (!openCurrent) return false;
  openCurrent();
  return true;
}

function Tree({
  nodes,
  selected,
  onOpen,
  depth = 0,
}: {
  nodes: TreeNode[];
  selected: string | null;
  onOpen: (path: string) => void;
  depth?: number;
}) {
  return (
    <ul className="code-tree" data-depth={depth}>
      {nodes.map((node) =>
        node.kind === "directory" ? (
          <li key={node.path}>
            <details>
              <summary className="code-tree-item">{node.name}</summary>
              <Tree nodes={node.children} selected={selected} onOpen={onOpen} depth={depth + 1} />
            </details>
          </li>
        ) : (
          <li key={node.path}>
            <button
              type="button"
              className="code-tree-item"
              aria-current={selected === node.path ? "true" : undefined}
              onClick={() => onOpen(node.path)}
            >
              {node.name}
            </button>
          </li>
        ),
      )}
    </ul>
  );
}

export function FilesPanel({ folder }: { folder: string }) {
  const dock = useDock();
  const [tree, setTree] = useState<TreeNode[] | null>(null);
  const [file, setFile] = useState<{ path: string; line?: number; text: string } | null>(null);
  const [draft, setDraft] = useState<string | null>(null);
  const [editors, setEditors] = useState<DetectedEditor[]>([]);
  const [editor, setEditor] = useState<EditorId | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const viewer = useRef<ViewerHandle | null>(null);

  const loadTree = useCallback(() => {
    void folderTree(folder)
      .then(setTree)
      .catch((cause) => setError(messageFromError(cause)));
  }, [folder]);
  useEffect(loadTree, [loadTree]);
  useEffect(() => {
    void codeEditors()
      .then((found) => {
        setEditors(found);
        setEditor((current) => current ?? found[0]?.id ?? null);
      })
      .catch(() => setEditors([]));
  }, []);

  const open = useCallback(
    (path: string, line?: number) => {
      setError(null);
      setNote(null);
      void hermesBridgeFileText(`${folder.replace(/\/+$/, "")}/${path}`)
        .then((text) => {
          if (text === null) {
            setError(t("This file cannot be shown as text."));
            return;
          }
          setFile({ path, line, text });
          setDraft(null);
        })
        .catch((cause) => setError(messageFromError(cause)));
    },
    [folder],
  );

  // A file the dock was asked to show (a tool row, the palette).
  useEffect(() => {
    if (dock.file) open(dock.file.path, dock.file.line);
  }, [dock.file, open]);

  const save = useCallback(() => {
    if (!file || draft === null || draft === file.text) return;
    setError(null);
    void saveCodeFile(folder, file.path, file.text, draft)
      .then(() => {
        setFile({ ...file, text: draft });
        setDraft(null);
        setNote(t("Saved. The timeline lists it as a change by hand."));
      })
      .catch((cause) => setError(messageFromError(cause)));
  }, [draft, file, folder]);

  const toEditor = useCallback(() => {
    if (!file || !editor) return;
    const line = viewer.current?.line() ?? file.line ?? 1;
    setError(null);
    void openInEditor(folder, file.path, line, editor).catch((cause) =>
      setError(messageFromError(cause)),
    );
  }, [editor, file, folder]);

  useEffect(() => {
    openCurrent = file && editor ? toEditor : null;
    return () => {
      openCurrent = null;
    };
  }, [editor, file, toEditor]);

  const editorName = editors.find((item) => item.id === editor)?.name;
  return (
    <div className="code-files">
      <nav className="code-files-tree" aria-label={t("Files of the working folder")}>
        <button type="button" className="btn btn-ghost code-files-refresh" onClick={loadTree}>
          <IconArrowRotateClockwise size={14} aria-hidden />
          {t("Refresh")}
        </button>
        {tree === null ? (
          <p className="code-tool-note">{t("Reading the folder")}</p>
        ) : (
          <Tree nodes={tree} selected={file?.path ?? null} onOpen={(path) => open(path)} />
        )}
      </nav>
      <div className="code-files-view">
        {file ? (
          <>
            <div className="code-files-head">
              <span className="code-files-path">{file.path}</span>
              {draft !== null && draft !== file.text ? (
                <button type="button" className="btn btn-secondary" onClick={save}>
                  {t("Save")}
                </button>
              ) : null}
              {editors.length > 1 ? (
                <select
                  className="code-files-editor"
                  aria-label={t("Your editor")}
                  value={editor ?? ""}
                  onChange={(event) => setEditor(event.target.value as EditorId)}
                >
                  {editors.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.name}
                    </option>
                  ))}
                </select>
              ) : null}
              <button
                type="button"
                className="btn btn-ghost"
                disabled={!editor}
                title={editor ? undefined : t("No editor found on this computer")}
                onClick={toEditor}
              >
                {editorName
                  ? t("Open in {editor} (⌘O)", { editor: editorName })
                  : t("Open in your editor (⌘O)")}
              </button>
            </div>
            {error ? (
              <p className="code-tool-note" data-tone="danger" role="alert">
                {error}
              </p>
            ) : null}
            {note ? (
              <p className="code-tool-note" role="status">
                {note}
              </p>
            ) : null}
            <FileViewer
              key={`${file.path}:${file.line ?? 0}`}
              text={file.text}
              line={file.line}
              label={t("Content of {path}", { path: file.path })}
              handle={viewer}
              onChange={setDraft}
              onSave={save}
            />
          </>
        ) : (
          <>
            {error ? (
              <p className="code-tool-note" data-tone="danger" role="alert">
                {error}
              </p>
            ) : null}
            <p className="code-tool-note">{t("Choose a file to read it here.")}</p>
          </>
        )}
      </div>
    </div>
  );
}
