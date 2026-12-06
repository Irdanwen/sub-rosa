import { useSyncExternalStore } from "react";
import type { Paper } from "./geometry";

/**
 * The page view's settings: whether notes are shown as pages, at what zoom,
 * and on which paper. Preferences, not properties of a note, like the fixed
 * formatting bar and reading mode: someone who checks their pages checks
 * every note that way.
 *
 * The paper is the export's own preference (the same key, the same region
 * rule as `src/lib/note-export.ts` on the export branch): the page view shows
 * the paper the PDF will be printed on, and choosing it here chooses it there.
 * When the two branches meet, `paperPreference`/`setPaperPreference` give way
 * to `preferredPaper`/`setPreferredPaper` (FORK_NOTES, "Page view").
 */
const VIEW_KEY = "os-june:note-page-view";
const ZOOM_KEY = "os-june:note-page-zoom";
const PAPER_KEY = "os-june:note-export-paper";

export type PageZoom = "fit" | "actual";

/** Where US Letter is the paper in the drawer; A4 everywhere else. */
const LETTER_REGIONS = new Set([
  "US",
  "CA",
  "MX",
  "PH",
  "CL",
  "CO",
  "VE",
  "CR",
  "GT",
  "PA",
  "DO",
  "PR",
  "SV",
  "NI",
  "HN",
]);

export function regionPaper(locale?: string): Paper {
  try {
    const tag = locale ?? Intl.DateTimeFormat().resolvedOptions().locale;
    const region = new Intl.Locale(tag).maximize().region;
    return region && LETTER_REGIONS.has(region) ? "letter" : "a4";
  } catch {
    return "a4";
  }
}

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
  const paper = stored(PAPER_KEY);
  return {
    on: stored(VIEW_KEY) === "on",
    zoom: stored(ZOOM_KEY) === "actual" ? "actual" : "fit",
    paper: paper === "a4" || paper === "letter" ? paper : regionPaper(),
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
  store(PAPER_KEY, paper);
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
