import { IconFolder1 } from "central-icons/IconFolder1";
import type { ReactNode } from "react";
import { workingDirDisplayName } from "../../lib/agent-session-working-dir";
import { t } from "../../lib/i18n";
import type { HermesSessionInfo } from "../../lib/tauri";
import { CodeSpaceMark } from "../code/CodeSpaceMark";
import { CodeSpaceTeam } from "./code-space-team";

export type CodeFolderGroup = { folder: string; sessions: HermesSessionInfo[] };

/** The Code chats grouped by folder, the folder of the latest chat first. */
export function groupByFolder(
  sessions: readonly HermesSessionInfo[],
  folders: ReadonlyMap<string, string>,
): CodeFolderGroup[] {
  const groups = new Map<string, HermesSessionInfo[]>();
  for (const session of sessions) {
    const folder = folders.get(session.id);
    if (!folder) continue;
    groups.set(folder, [...(groups.get(folder) ?? []), session]);
  }
  return [...groups].map(([folder, list]) => ({ folder, sessions: list }));
}

/**
 * The Code space: the working folders, and under each the chats whose Code
 * mode is on (the runs). A run is a chat: it opens as one, and its row is the
 * chat's row. The team has its own place at the end (code-space-team.tsx).
 */
export function CodeSpace({
  sessions,
  folders,
  renderRow,
  onNewChat,
  onChooseFolder,
}: {
  sessions: readonly HermesSessionInfo[];
  folders: ReadonlyMap<string, string>;
  renderRow: (session: HermesSessionInfo) => ReactNode;
  onNewChat: () => void;
  /** Starts a chat and opens the folder picker the composer already has. */
  onChooseFolder: () => void;
}) {
  const groups = groupByFolder(sessions, folders);
  return (
    <section className="sidebar-section code-space" aria-label={t("Code")}>
      <div className="section-title code-space-title">
        <span className="section-title-label">
          <CodeSpaceMark />
        </span>
      </div>
      <div className="notes-nav-wrap">
        <div className="notes-nav">
          {groups.length === 0 ? (
            <div className="code-space-first">
              <p className="code-space-first-title">{t("Work on code, one folder at a time")}</p>
              <ol className="code-space-first-steps">
                <li>{t("Choose a working folder, or pick one under the message box.")}</li>
                <li>{t("Press Code to list every file the assistant changes.")}</li>
                <li>{t("Keep or revert each change. Nothing changes without your review.")}</li>
              </ol>
              <button type="button" className="code-space-first-action" onClick={onChooseFolder}>
                {t("Choose a folder")}
              </button>
              <button type="button" className="code-space-first-skip" onClick={onNewChat}>
                {t("Start a chat")}
              </button>
            </div>
          ) : (
            groups.map((group) => (
              <div key={group.folder} className="code-space-folder">
                <div className="code-space-folder-head" title={group.folder}>
                  <IconFolder1 size={14} aria-hidden />
                  <span className="code-space-folder-name">
                    {workingDirDisplayName(group.folder)}
                  </span>
                  <span className="code-space-folder-count">{group.sessions.length}</span>
                </div>
                {group.sessions.map((session) => renderRow(session))}
              </div>
            ))
          )}
          <CodeSpaceTeam />
        </div>
      </div>
    </section>
  );
}
