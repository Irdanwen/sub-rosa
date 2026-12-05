/**
 * Code mode's dock (lots C2.3 to C2.6): the panel along the bottom of the
 * window that holds the run's steps, the person's terminal, the files and
 * the plan. It does not take the keyboard away from the chat (it is not a
 * modal surface), and the session bar's buttons and the palette open it.
 */

import { useSyncExternalStore } from "react";

export type DockTab = "steps" | "terminal" | "files" | "plan" | "git" | "wiki" | "team";

type DockState = {
  open: boolean;
  tab: DockTab;
  /** A step the rail opens its way back on (⌘Z), and when it was asked. */
  rewindTo?: number;
  rewindAt?: number;
  /** A file the viewer opens, and its line. */
  file?: { path: string; line?: number };
};

let state: DockState = { open: false, tab: "steps" };
let version = 0;
const listeners = new Set<() => void>();

function changed(next: DockState) {
  state = next;
  version += 1;
  for (const listener of listeners) listener();
}

export function openDock(tab: DockTab, extra: Omit<DockState, "open" | "tab"> = {}): void {
  changed({ open: true, tab, ...extra });
}

/** Opens the tab, or closes the dock when that tab is what it shows. */
export function toggleDock(tab: DockTab): void {
  if (state.open && state.tab === tab) changed({ ...state, open: false });
  else changed({ open: true, tab });
}

export function closeDock(): void {
  if (state.open) changed({ ...state, open: false });
}

export function useDock(): DockState {
  useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => version,
  );
  return state;
}

/** Where Code mode's fixed surfaces (the dock, the review panel) are
 * rendered: in the shell, which sets the animated --sidebar-w-current they
 * ride, like the files panel; the page itself when there is no shell (a
 * lab, a test). */
export function codeSurfaceRoot(): HTMLElement {
  return document.querySelector<HTMLElement>(".app-shell") ?? document.body;
}
