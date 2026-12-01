/**
 * The two spaces of the desktop sidebar (lot X2): Chat, and Code.
 *
 * A space is a way of looking at the sidebar, nothing more. Choosing one
 * moves no data and converts no chat: a chat in Code mode stays an ordinary
 * chat (ADR-0090), the Code space only lists the ones whose Code mode is on,
 * grouped by their folder, and the Chat space lists the others. The choice
 * is an interface state kept on this device (never synchronised, never a
 * column of a chat), and it is set on the document root as `data-space` so
 * the style sheets can mark the mode without a component being told.
 */
import { useSyncExternalStore } from "react";
import { isMacLikePlatform } from "../platform";

export type Space = "chat" | "code";

export const SPACES: readonly Space[] = ["chat", "code"];

/** Where the choice is kept on this device. */
export const SPACE_STORAGE_KEY = "os-june:space";

/** Which gesture changed the space: only a pointer gets the slide. */
export type SpaceVia = "pointer" | "keyboard" | "restore";

type Listener = () => void;

const listeners = new Set<Listener>();
let current: Space | null = null;
let lastVia: SpaceVia = "restore";

function isSpace(value: unknown): value is Space {
  return value === "chat" || value === "code";
}

function read(): Space {
  try {
    const stored = window.localStorage.getItem(SPACE_STORAGE_KEY);
    if (isSpace(stored)) return stored;
  } catch {
    // Storage can be refused (a private window): the Chat space is the default.
  }
  return "chat";
}

function paint(space: Space) {
  if (typeof document !== "undefined") document.documentElement.dataset.space = space;
}

/** The space now, read once from the device and kept in memory after. */
export function currentSpace(): Space {
  if (current === null) {
    current = read();
    paint(current);
  }
  return current;
}

/** How the last change was made (the stage reads it to choose its motion). */
export function lastSpaceVia(): SpaceVia {
  return lastVia;
}

/** Chooses a space. Nothing but the choice itself is written. */
export function setSpace(space: Space, via: SpaceVia = "pointer"): void {
  if (!isSpace(space)) return;
  if (currentSpace() === space) return;
  current = space;
  lastVia = via;
  paint(space);
  try {
    window.localStorage.setItem(SPACE_STORAGE_KEY, space);
  } catch {
    // The choice holds for this window even when it cannot be kept.
  }
  for (const listener of listeners) listener();
}

/** Back to the other space. */
export function toggleSpace(via: SpaceVia = "keyboard"): void {
  setSpace(currentSpace() === "chat" ? "code" : "chat", via);
}

function subscribe(listener: Listener) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The space, kept current. */
export function useSpace(): Space {
  return useSyncExternalStore(subscribe, currentSpace, () => "chat");
}

/** Forgets the memory copy (tests only: the next read asks the device). */
export function resetSpaceForTests(): void {
  current = null;
  lastVia = "restore";
  if (typeof document !== "undefined") delete document.documentElement.dataset.space;
}

/** The keys that go to a space: ⌥⌘← is Chat and ⌥⌘→ is Code, on the side of
 * the sidebar where each one sits. Where the Command key is absent the same
 * chord is Ctrl Alt. */
export function spaceOfKey(
  event: Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey">,
  mac: boolean = isMacLikePlatform(),
): Space | null {
  if (!event.altKey || event.shiftKey) return null;
  const primary = mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  if (!primary) return null;
  if (event.key === "ArrowLeft") return "chat";
  if (event.key === "ArrowRight") return "code";
  return null;
}

/** The chord as a person reads it. */
export function spaceShortcutLabel(space: Space, mac: boolean = isMacLikePlatform()): string {
  const arrow = space === "chat" ? "←" : "→";
  return mac ? `⌥⌘${arrow}` : `Ctrl Alt ${arrow}`;
}
