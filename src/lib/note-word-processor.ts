import { useSyncExternalStore } from "react";

/**
 * Whether the note editor shows its fixed formatting bar ("word processor
 * mode"). A preference, not a property of a note: someone who writes with a
 * bar in view writes every note that way. Stored under the app's own prefix,
 * like reading mode, and shared by every editor and toggle on the page.
 */
const KEY = "os-june:note-word-processor";

const listeners = new Set<() => void>();

function read(): boolean {
  try {
    return window.localStorage.getItem(KEY) === "on";
  } catch {
    return false;
  }
}

let current = read();

export function wordProcessorEnabled(): boolean {
  return current;
}

export function setWordProcessor(on: boolean) {
  current = on;
  try {
    window.localStorage.setItem(KEY, on ? "on" : "off");
  } catch {
    // A browser with storage blocked still gets the mode, just not the memory.
  }
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useWordProcessor(): [boolean, (on: boolean) => void] {
  const on = useSyncExternalStore(subscribe, wordProcessorEnabled, wordProcessorEnabled);
  return [on, setWordProcessor];
}
