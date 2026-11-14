/**
 * The terminals of Code mode (lots C2.1 and C2.4): the colours they take
 * from the theme, kept current when the theme changes, and the person's own
 * terminal, a shell Rust runs in a pseudo-terminal (`code::surface::terminal`).
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

/** The event a terminal's output arrives on (`TERMINAL_EVENT` in Rust). */
export const CODE_TERMINAL_EVENT = "subrosa://code-terminal";

/** A colour token as `#rrggbb`, which xterm reads (a token may be written as
 * `color-mix()` or `oklch()`): resolved by the browser, drawn once on a
 * canvas and read back. */
export function tokenColour(name: string, fallback: string): string {
  const probe = document.createElement("span");
  probe.style.color = `var(${name})`;
  document.body.appendChild(probe);
  const resolved = getComputedStyle(probe).color;
  probe.remove();
  const context = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  if (!context || !resolved) return fallback;
  context.fillStyle = fallback;
  context.fillStyle = resolved;
  context.fillRect(0, 0, 1, 1);
  const [red = 0, green = 0, blue = 0] = context.getImageData(0, 0, 1, 1).data;
  return `#${[red, green, blue].map((part) => part.toString(16).padStart(2, "0")).join("")}`;
}

export type TerminalColours = {
  background: string;
  foreground: string;
  cursor: string;
  selectionBackground: string;
};

/** The theme's colours for a terminal, read now. */
export function terminalColours(options: { cursor: boolean }): TerminalColours {
  const foreground = tokenColour("--foreground", "#111111");
  return {
    background: tokenColour("--surface-subtle", "#f5f5f5"),
    foreground,
    cursor: options.cursor ? foreground : "transparent",
    selectionBackground: tokenColour("--selection", "#b4d5fe"),
  };
}

/** Calls `onChange` whenever the theme may have changed (the app's choice on
 * the root element, or the system's when the app follows it). */
export function watchTheme(onChange: () => void): () => void {
  const observer = new MutationObserver(onChange);
  observer.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["data-theme", "class", "style"],
  });
  const media =
    typeof window.matchMedia === "function"
      ? window.matchMedia("(prefers-color-scheme: dark)")
      : null;
  media?.addEventListener("change", onChange);
  return () => {
    observer.disconnect();
    media?.removeEventListener("change", onChange);
  };
}

/** The width of one cell of a monospaced font, measured. */
export function cellWidth(family: string, size: string): number {
  const context = document.createElement("canvas").getContext("2d");
  if (!context) return 7;
  context.font = `${size} ${family}`;
  return Math.max(1, context.measureText("W".repeat(10)).width / 10);
}

/** Whether this DOM can host xterm: a real layout engine, not the unit
 * tests' DOM (no canvas, no measures). */
export function canHostTerminal(): boolean {
  return (
    import.meta.env.MODE !== "test" &&
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    !/jsdom/i.test(window.navigator.userAgent)
  );
}

type XtermModule = typeof import("@xterm/xterm");
let loading: Promise<XtermModule> | null = null;

/** xterm.js and its stylesheet, loaded on first use. */
export function loadXterm(): Promise<XtermModule> {
  loading ??= Promise.all([import("@xterm/xterm"), import("@xterm/xterm/css/xterm.css")]).then(
    ([module]) => module,
  );
  return loading;
}

/* ------------------------------------------------------------------ *
 * The person's terminal
 * ------------------------------------------------------------------ */

export type TerminalOutput = { id: string; data?: string; exited?: number };

export function openPersonTerminal(
  folder: string,
  cols: number,
  rows: number,
): Promise<{ id: string; shell: string }> {
  return invoke("code_terminal_open", { request: { folder, cols, rows } });
}

export function writePersonTerminal(id: string, data: string): Promise<void> {
  return invoke("code_terminal_write", { request: { id, data } });
}

export function resizePersonTerminal(id: string, cols: number, rows: number): Promise<void> {
  return invoke("code_terminal_resize", { request: { id, cols, rows } });
}

export function closePersonTerminal(id: string): Promise<void> {
  return invoke("code_terminal_close", { request: { id } });
}

export function listenPersonTerminal(
  onOutput: (output: TerminalOutput) => void,
): Promise<() => void> {
  return listen<TerminalOutput>(CODE_TERMINAL_EVENT, (event) => onOutput(event.payload));
}

/** The bytes of a chunk of output (base64 from Rust: a chunk may cut a
 * character, which xterm joins again). */
export function outputBytes(data: string): Uint8Array {
  const binary = atob(data);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
  return bytes;
}
