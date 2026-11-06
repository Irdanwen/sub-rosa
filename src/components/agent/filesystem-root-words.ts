import { t } from "../../lib/i18n";
import type { HermesFilesystemEntry } from "../../lib/tauri";

/** The words a person reads for each folder of the Files panel, by its id
 * (ADR-0140): the native side's label is only a fallback. */
export function filesystemRootWords(root: { id: string; label: string; description: string }) {
  switch (root.id) {
    case "workspace":
      return {
        label: t("Workspace"),
        description: t("Files of sandboxed sessions and what they produce."),
      };
    case "workspace-unrestricted":
      return {
        label: t("Unrestricted workspace"),
        description: t("Files of unrestricted sessions, and the files you attach."),
      };
    case "memory":
      return { label: t("Memory"), description: t("The assistant's memory files.") };
    default:
      return { label: root.label, description: root.description };
  }
}

/** The entries whose name or path holds `query` (lowercased), and the
 * folders that lead to one. */
export function filterFilesystemEntries(
  entries: HermesFilesystemEntry[],
  query: string,
): HermesFilesystemEntry[] {
  if (!query) return entries;
  const holds = (value: unknown) =>
    (typeof value === "string" ? value : "").toLowerCase().includes(query);
  return entries.flatMap((entry) => {
    const children = filterFilesystemEntries(entry.children ?? [], query);
    if (holds(entry.name) || holds(entry.path) || children.length) {
      return [{ ...entry, children }];
    }
    return [];
  });
}
