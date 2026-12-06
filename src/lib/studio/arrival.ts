// A render arriving in the media (ADR-0170, B5): its card fades in once, and
// a short chime says so. The chime is the person's to turn off, and starts
// off when the system asks for less motion: someone who has asked their
// computer to calm down did not ask for a sound either.
//
// What counts as an arrival is decided here, not by the gallery: a file that
// was not in the list the media last read, that a model made (an import is
// the person's own gesture, already seen), and that is recent. The first read
// of a list announces nothing: opening the media is not an arrival.

import { useCallback, useEffect, useRef, useState } from "react";
import arrivalChime from "../../assets/studio-sounds/arrival.m4a";
import type { StudioArtifact } from "./types";

export const ARRIVAL_SOUND_KEY = "os-june:studio-arrival-sound";
const ARRIVAL_SOUND_EVENT = "subrosa:studio:arrival-sound";

/** A file made more than this long ago is a file found, not one arriving. */
export const ARRIVAL_WINDOW_MS = 10 * 60 * 1000;
/** Arrivals closer together than this share one chime. */
export const CHIME_GAP_MS = 1500;

/** Files the person made with their own hands: a montage they exported is
 * not news to them, as an import is not. */
const OWN_GESTURES: readonly string[] = ["assembly"];

export function reducedMotion(): boolean {
  try {
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

/** Whether the chime plays: the person's choice, else on unless the system
 * reduces motion. */
export function arrivalSoundOn(): boolean {
  try {
    const stored = window.localStorage.getItem(ARRIVAL_SOUND_KEY);
    if (stored === "on") return true;
    if (stored === "off") return false;
  } catch {
    // No storage: the system's preference decides.
  }
  return !reducedMotion();
}

export function setArrivalSound(on: boolean): void {
  try {
    window.localStorage.setItem(ARRIVAL_SOUND_KEY, on ? "on" : "off");
  } catch {
    // The choice still holds for this window.
  }
  window.dispatchEvent(new CustomEvent(ARRIVAL_SOUND_EVENT, { detail: on }));
}

/** The chime setting, kept in step across every surface that shows it. */
export function useArrivalSound(): [boolean, (on: boolean) => void] {
  const [on, setOn] = useState(arrivalSoundOn);
  useEffect(() => {
    const sync = () => setOn(arrivalSoundOn());
    // The person's choice here or in another window, and the system's when
    // they have not chosen.
    window.addEventListener(ARRIVAL_SOUND_EVENT, sync);
    window.addEventListener("storage", sync);
    let motion: MediaQueryList | undefined;
    try {
      motion = window.matchMedia("(prefers-reduced-motion: reduce)");
      motion.addEventListener?.("change", sync);
    } catch {
      // No media queries: the stored choice is all there is.
    }
    return () => {
      window.removeEventListener(ARRIVAL_SOUND_EVENT, sync);
      window.removeEventListener("storage", sync);
      motion?.removeEventListener?.("change", sync);
    };
  }, []);
  return [on, setArrivalSound];
}

/** The files of `next` that arrived since `seen` was read. */
export function arrivals(
  seen: ReadonlySet<string> | undefined,
  next: readonly Pick<StudioArtifact, "id" | "model" | "createdAt">[],
  now: number = Date.now(),
): string[] {
  if (!seen) return [];
  return next
    .filter(
      (artifact) =>
        !seen.has(artifact.id) &&
        Boolean(artifact.model) &&
        !OWN_GESTURES.includes(artifact.model) &&
        now - artifact.createdAt < ARRIVAL_WINDOW_MS,
    )
    .map((artifact) => artifact.id);
}

let lastChime = Number.NEGATIVE_INFINITY;

/** Say that something arrived: one chime, quiet, and never twice at once. */
export function announceArrival(now: number = Date.now()): boolean {
  if (!arrivalSoundOn() || now - lastChime < CHIME_GAP_MS) return false;
  lastChime = now;
  try {
    const chime = new Audio(arrivalChime);
    chime.volume = 0.5;
    void chime.play().catch(() => undefined);
  } catch {
    // A webview without audio plays nothing; the card still fades in.
  }
  return true;
}

/** How long a landed card keeps its mark: its fade, with room to start. */
export const ARRIVAL_MARK_MS = 1000;

/**
 * The arrivals of one media, as its grid shows them, shared by the desktop
 * and the phone. `observe` is handed what the media holds after each read;
 * what arrived since the last read chimes once and is marked for its fade.
 * The first read marks nothing. Under reduced motion nothing is marked, and
 * a mark lasts the fade only: a card off screen now does not fade in later,
 * out of context.
 */
export function useArrivalMarks(): {
  arrived: ReadonlySet<string>;
  observe: (held: readonly Pick<StudioArtifact, "id" | "model" | "createdAt">[]) => string[];
  settle: (id: string) => void;
} {
  const seen = useRef<Set<string> | undefined>(undefined);
  const [arrived, setArrived] = useState<ReadonlySet<string>>(() => new Set());
  const timers = useRef(new Set<number>());
  useEffect(() => {
    const pending = timers.current;
    return () => {
      for (const timer of pending) window.clearTimeout(timer);
      pending.clear();
    };
  }, []);
  const unmark = useCallback((ids: readonly string[]) => {
    setArrived((current) => {
      if (!ids.some((id) => current.has(id))) return current;
      const next = new Set(current);
      for (const id of ids) next.delete(id);
      return next;
    });
  }, []);
  const observe = useCallback(
    (held: readonly Pick<StudioArtifact, "id" | "model" | "createdAt">[]) => {
      const landed = arrivals(seen.current, held);
      seen.current = new Set(held.map((entry) => entry.id));
      if (landed.length === 0) return landed;
      announceArrival();
      if (!reducedMotion()) {
        setArrived((current) => new Set([...current, ...landed]));
        const timer = window.setTimeout(() => {
          timers.current.delete(timer);
          unmark(landed);
        }, ARRIVAL_MARK_MS);
        timers.current.add(timer);
      }
      return landed;
    },
    [unmark],
  );
  const settle = useCallback((id: string) => unmark([id]), [unmark]);
  return { arrived, observe, settle };
}
