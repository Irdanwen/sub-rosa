import { useEffect, useMemo, useState } from "react";
import { CODE_MODE_CHANGED_EVENT, codeModeStatus } from "../../lib/code-mode";
import { sessionWorkingDir } from "../../lib/agent-session-working-dir";

/**
 * The chats whose Code mode is on, with their folder: only a chat with a
 * working folder can be in Code mode, so only those are asked, and Rust's
 * record is the answer (never a guess from the folder). Read again when a
 * chat's Code mode changes.
 */
export function useCodeChatFolders(sessionIds: readonly string[]): ReadonlyMap<string, string> {
  const [folders, setFolders] = useState<ReadonlyMap<string, string>>(new Map());
  const [version, setVersion] = useState(0);
  const key = sessionIds.join("\u0000");

  useEffect(() => {
    const onChange = () => setVersion((v) => v + 1);
    window.addEventListener(CODE_MODE_CHANGED_EVENT, onChange);
    return () => window.removeEventListener(CODE_MODE_CHANGED_EVENT, onChange);
  }, []);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `key` stands for the ids and `version` for a change
  useEffect(() => {
    let live = true;
    const candidates = sessionIds
      .map((id) => [id, sessionWorkingDir(id)] as const)
      .filter((entry): entry is readonly [string, string] => Boolean(entry[1]));
    void Promise.all(
      candidates.map(async ([id, folder]) => {
        try {
          const status = await codeModeStatus(id);
          return status.active && (!status.folder || status.folder === folder)
            ? ([id, status.folder ?? folder] as const)
            : null;
        } catch {
          // Whether it is in Code mode cannot be told: it is not listed there.
          return null;
        }
      }),
    ).then((found) => {
      if (!live) return;
      setFolders(new Map(found.filter((entry): entry is readonly [string, string] => !!entry)));
    });
    return () => {
      live = false;
    };
  }, [key, version]);

  return useMemo(() => folders, [folders]);
}
