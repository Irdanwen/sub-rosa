import { useSyncExternalStore } from "react";
import { preferredPaper, regionPaper, setPreferredPaper } from "../note-export";
import type { Paper } from "./geometry";

/**
 * The page view's settings: whether notes are shown as pages, at what zoom,
 * and on which paper. Preferences, not properties of a note, like the fixed
 * formatting bar and reading mode: someone who checks their pages checks
 * every note that way.
 *
 * The paper is the export's own preference (`preferredPaper` and
 * `setPreferredPaper` in `src/lib/note-export.ts`: one key, one region rule):
 * the page view shows the paper the PDF will be printed on, and choosing it
 * here chooses it there. What this module adds is the subscription the export
 * has no need of.
 */
const VIEW_KEY = "os-june:note-page-view";
const ZOOM_KEY = "os-june:note-page-zoom";

export type PageZoom = "fit" | "actual";

export { regionPaper };

function stored(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function store(key: string, value: string) {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Storage refused: the choice holds for this session only.
  }
}

export type PageSettings = { on: boolean; zoom: PageZoom; paper: Paper };

function read(): PageSettings {
  return {
    on: stored(VIEW_KEY) === "on",
    zoom: stored(ZOOM_KEY) === "actual" ? "actual" : "fit",
    paper: preferredPaper(),
  };
}

let current = read();
const listeners = new Set<() => void>();

function publish(next: PageSettings) {
  current = next;
  for (const listener of listeners) listener();
}

export function pageSettings(): PageSettings {
  return current;
}

export function setPageView(on: boolean) {
  store(VIEW_KEY, on ? "on" : "off");
  publish({ ...current, on });
}

export function setPageZoom(zoom: PageZoom) {
  store(ZOOM_KEY, zoom);
  publish({ ...current, zoom });
}

export function setPaperPreference(paper: Paper) {
  setPreferredPaper(paper);
  publish({ ...current, paper });
}

/** Re-reads storage: another surface (the export menu) may have chosen a paper. */
export function refreshPageSettings() {
  const next = read();
  if (next.on !== current.on || next.zoom !== current.zoom || next.paper !== current.paper) {
    publish(next);
  }
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function usePageSettings(): PageSettings {
  return useSyncExternalStore(subscribe, pageSettings, pageSettings);
}
