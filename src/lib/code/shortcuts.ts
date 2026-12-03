/**
 * Code mode's keyboard (lot C2.7): the map of section 6 of the plan, each
 * shortcut with a visible equivalent (a button of the session bar, the
 * dock, the review or the approval card) and offered in the ⌘K palette as a
 * command of this screen.
 *
 * | Shortcut | What it does | Its visible equivalent |
 * |---|---|---|
 * | ⌘K | the palette | the sidebar's search |
 * | J K, A R, C | move, keep, revert, comment a part | the review's buttons |
 * | ⇧Tab, ⌥⇧P | Plan or Build | the run bar's mode |
 * | ⌘↵ | approve once | the card's "Approve once" |
 * | Esc | stop the assistant | the composer's Stop |
 * | ⌃` | your terminal | the session bar's Terminal |
 * | ⌘Z | go back one step | the rail's "Go back here" |
 * | ⌘O | open in your editor | the viewer's "Open in…" |
 *
 * A key that a field needs is left to it: ⌘Z undoes typing, and ⇧Tab moves
 * the focus back, whenever a field or a control has the focus. The mode has
 * a second key that takes nothing from the focus, ⌥⇧P, which acts from the
 * composer too (L21): ⇧Tab alone could never reach it from where a person
 * types.
 */

import { t } from "../i18n";
import type { ContextualCommand } from "../contextual-commands";
import { standingSteps, type TimelineStep } from "./timeline";

export type CodeShortcut = {
  id: string;
  label: string;
  shortcut: string;
  keywords?: string;
};

/** The map, as the palette and the tests read it. */
export function codeShortcutMap(): CodeShortcut[] {
  return [
    {
      id: "review",
      label: t("Review the changes part by part"),
      shortcut: "J K · A R · C",
      keywords: "hunk keep revert comment",
    },
    {
      id: "mode",
      label: t("Switch between Plan and Build"),
      shortcut: "⇧Tab · ⌥⇧P",
      keywords: "mode plan build auto",
    },
    { id: "approve", label: t("Approve once"), shortcut: "⌘↵", keywords: "approval allow" },
    { id: "stop", label: t("Stop the assistant"), shortcut: "Esc", keywords: "interrupt" },
    { id: "terminal", label: t("Open your terminal"), shortcut: "⌃`", keywords: "shell console" },
    {
      id: "rewind",
      label: t("Go back one step"),
      shortcut: "⌘Z",
      keywords: "rewind undo timeline",
    },
    {
      id: "editor",
      label: t("Open in your editor"),
      shortcut: "⌘O",
      keywords: "vscode zed cursor xcode",
    },
    { id: "files", label: t("Show the files"), shortcut: "", keywords: "tree viewer" },
    { id: "steps", label: t("Show the steps"), shortcut: "", keywords: "rail timeline" },
  ];
}

export type ShortcutActions = Record<string, () => void>;

/** The palette's commands for this screen. */
export function codeCommands(actions: ShortcutActions): ContextualCommand[] {
  return codeShortcutMap()
    .filter((item) => actions[item.id])
    .map((item) => ({
      id: `code:${item.id}`,
      label: item.label,
      ...(item.shortcut ? { shortcut: item.shortcut } : {}),
      keywords: item.keywords,
      run: () => actions[item.id]?.(),
    }));
}

/** Whether the focus is where a key belongs to what has it. */
export function focusTakesKeys(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable || target.closest(".xterm, .cm-editor")) return true;
  if (target instanceof HTMLInputElement) {
    return !["checkbox", "radio", "button", "submit", "reset"].includes(target.type);
  }
  return target.tagName === "TEXTAREA" || target.tagName === "SELECT";
}

/** The shortcut a key press is, among those this module handles. */
export function shortcutOf(event: KeyboardEvent): string | null {
  const command = event.metaKey || event.ctrlKey;
  if (event.ctrlKey && !event.metaKey && (event.key === "`" || event.code === "Backquote")) {
    return "terminal";
  }
  if (event.key === "Tab" && event.shiftKey && !command && !event.altKey) return "mode";
  // By the physical key: Option turns P into another character on a Mac.
  if (event.code === "KeyP" && event.altKey && event.shiftKey && !command) return "mode-anywhere";
  if (command && event.key === "Enter") return "approve";
  if (command && !event.shiftKey && event.key.toLowerCase() === "z") return "rewind";
  if (command && !event.shiftKey && event.key.toLowerCase() === "o") return "editor";
  return null;
}

/** Whether `shortcut` may act with the focus where it is. ⌃`, ⌘O and ⌥⇧P act
 * everywhere; ⌘Z and ⌘↵ leave a field its own; ⇧Tab acts only when nothing
 * has the focus, so it never takes the focus's way back. */
export function shortcutMayAct(shortcut: string, target: EventTarget | null): boolean {
  if (shortcut === "terminal" || shortcut === "editor" || shortcut === "mode-anywhere") return true;
  if (shortcut === "mode") {
    return !(target instanceof HTMLElement) || target === document.body;
  }
  return !focusTakesKeys(target);
}

/** The action (and palette command) a shortcut runs: ⌥⇧P is the mode's. */
export function actionOf(shortcut: string): string {
  return shortcut === "mode-anywhere" ? "mode" : shortcut;
}

/** The step ⌘Z goes back to: the one before the last that stands. */
export function stepBeforeLast(steps: TimelineStep[]): number | null {
  const standing = [...standingSteps(steps)].sort((a, b) => a - b);
  if (standing.length === 0) return null;
  return standing.length >= 2 ? (standing[standing.length - 2] ?? 0) : 0;
}

/** The approval card's "Approve once" that is waiting, the latest. */
export function pendingApproveOnce(): HTMLButtonElement | null {
  const label = t("Approve once");
  const buttons = [
    ...document.querySelectorAll<HTMLButtonElement>(
      ".agent-approval-card .agent-approval-actions button",
    ),
  ].filter((button) => !button.disabled && button.textContent?.trim() === label);
  return buttons[buttons.length - 1] ?? null;
}
