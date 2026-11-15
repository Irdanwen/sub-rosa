/**
 * The person's files in Code mode (lot C2.6): the folder's tree (from the
 * app's file listing, `hermes_bridge_filesystem_snapshot`), a file saved
 * from the viewer (Rust writes it only if it still holds what was shown),
 * and "Open in your editor" at a line, in the editors Rust found.
 */

import { invoke } from "@tauri-apps/api/core";
import { type HermesFilesystemEntry, hermesBridgeFilesystemSnapshot } from "../tauri";

export type EditorId = "vscode" | "cursor" | "zed" | "xcode";
export type DetectedEditor = { id: EditorId; name: string };

export function codeEditors(): Promise<DetectedEditor[]> {
  return invoke<DetectedEditor[]>("code_editors");
}

export function openInEditor(
  folder: string,
  path: string,
  line: number,
  editor: EditorId,
): Promise<void> {
  return invoke<void>("code_open_in_editor", { request: { folder, path, line, editor } });
}

export function saveCodeFile(
  folder: string,
  path: string,
  expected: string,
  content: string,
): Promise<void> {
  return invoke<void>("code_file_save", { request: { folder, path, expected, content } });
}

export type TreeNode = {
  name: string;
  /** Relative to the folder, `/`-separated. */
  path: string;
  kind: "directory" | "file";
  children: TreeNode[];
};

/** `absolute` relative to `folder`, or `null` when it is not inside. */
export function relativeTo(folder: string, absolute: string): string | null {
  const root = folder.replace(/\/+$/, "");
  if (absolute === root) return "";
  return absolute.startsWith(`${root}/`) ? absolute.slice(root.length + 1) : null;
}

/** The folder's entries as a tree, directories first, `.git` left out. */
export function treeOf(folder: string, entries: HermesFilesystemEntry[]): TreeNode[] {
  const nodes: TreeNode[] = [];
  for (const entry of entries) {
    if (entry.name === ".git") continue;
    const path = relativeTo(folder, entry.path);
    if (path === null || path === "") continue;
    nodes.push({
      name: entry.name,
      path,
      kind: entry.kind === "directory" ? "directory" : "file",
      children: entry.children ? treeOf(folder, entry.children) : [],
    });
  }
  return nodes.sort(
    (a, b) =>
      Number(b.kind === "directory") - Number(a.kind === "directory") ||
      a.name.localeCompare(b.name),
  );
}

/** The tree of `folder`, from the app's listing of the working folders. */
export async function folderTree(folder: string): Promise<TreeNode[] | null> {
  const snapshot = await hermesBridgeFilesystemSnapshot();
  const root = snapshot.roots.find(
    (item) => item.path.replace(/\/+$/, "") === folder.replace(/\/+$/, ""),
  );
  return root ? treeOf(folder, root.entries) : null;
}
