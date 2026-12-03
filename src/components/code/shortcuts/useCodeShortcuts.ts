import { useEffect, useRef } from "react";
import { clearContextualCommands, setContextualCommands } from "../../../lib/contextual-commands";
import { openDock, toggleDock } from "../../../lib/code/dock";
import { nextMode, useRunMode } from "../../../lib/code/modes";
import {
  actionOf,
  codeCommands,
  pendingApproveOnce,
  type ShortcutActions,
  shortcutMayAct,
  shortcutOf,
  stepBeforeLast,
} from "../../../lib/code/shortcuts";
import { codeTimeline } from "../../../lib/code/timeline";
import { openCurrentFileInEditor } from "../files/FilesPanel";

/**
 * Code mode's keyboard and its palette commands (lot C2.7), while the mode
 * is on in the chat on screen. Every action here is also a button: the map
 * in `src/lib/code/shortcuts.ts` names each one's visible equivalent.
 */
export function useCodeShortcuts({
  sessionId,
  on,
  openReview,
}: {
  sessionId: string;
  on: boolean;
  openReview: () => void;
}) {
  const { mode, set } = useRunMode(sessionId, on);
  const actions = useRef<ShortcutActions>({});
  actions.current = {
    review: openReview,
    mode: () => {
      void set(nextMode(mode.mode)).catch(() => undefined);
    },
    approve: () => pendingApproveOnce()?.click(),
    // The workspace stops a turn on Escape (its Stop button's key).
    stop: () => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })),
    terminal: () => toggleDock("terminal"),
    rewind: () => {
      void codeTimeline(sessionId)
        .then((timeline) => {
          const to = stepBeforeLast(timeline.steps);
          if (to !== null) openDock("steps", { rewindTo: to, rewindAt: Date.now() });
          else openDock("steps");
        })
        .catch(() => openDock("steps"));
    },
    editor: () => {
      if (!openCurrentFileInEditor()) openDock("files");
    },
    files: () => openDock("files"),
    steps: () => openDock("steps"),
  };

  useEffect(() => {
    if (!on) return;
    const owner = `code-mode:${sessionId}`;
    const run = (id: string) => () => actions.current[id]?.();
    setContextualCommands(
      owner,
      codeCommands(Object.fromEntries(Object.keys(actions.current).map((id) => [id, run(id)]))),
    );
    return () => clearContextualCommands(owner);
  }, [on, sessionId]);

  useEffect(() => {
    if (!on) return;
    const onKey = (event: KeyboardEvent) => {
      const shortcut = shortcutOf(event);
      if (!shortcut || !shortcutMayAct(shortcut, event.target)) return;
      if (shortcut === "approve" && !pendingApproveOnce()) return;
      event.preventDefault();
      event.stopPropagation();
      actions.current[actionOf(shortcut)]?.();
    };
    // Capture: the person's terminal would take ⌃` for itself otherwise.
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [on]);
}
