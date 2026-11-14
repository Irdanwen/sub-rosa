import { useEffect, useRef, useState } from "react";
import { stripAnsi } from "../../../lib/code/tool-events";
import { t } from "../../../lib/i18n";

/**
 * A shell's output in a terminal that only reads (lot C2.1): xterm.js (MIT),
 * loaded on first use so the chat's bundle does not carry it, with no input
 * at all (`disableStdin`). Colours come from the theme's tokens, read when it
 * mounts. Until xterm is there, and where it cannot run (a test DOM), the
 * same text is a plain block, which also stays for screen readers.
 */

/** The most rows the terminal shows before it scrolls. */
const MAX_ROWS = 16;
const MIN_ROWS = 3;

type XtermModule = typeof import("@xterm/xterm");
let loading: Promise<XtermModule> | null = null;

function loadXterm(): Promise<XtermModule> {
  loading ??= Promise.all([import("@xterm/xterm"), import("@xterm/xterm/css/xterm.css")]).then(
    ([module]) => module,
  );
  return loading;
}

/** Whether this DOM can host xterm: a real layout engine, not the unit
 * tests' DOM (no canvas, no measures), where the plain block is the output. */
function canHostTerminal(): boolean {
  return (
    import.meta.env.MODE !== "test" &&
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    !/jsdom/i.test(window.navigator.userAgent)
  );
}

/** A colour token as `#rrggbb`, which xterm reads (a token may be written
 * as `color-mix()` or `oklch()`): resolved by the browser, drawn once on a
 * canvas and read back. */
function token(name: string, fallback: string): string {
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

/** The width of one cell of a monospaced font, measured. */
function charWidth(family: string, size: string): number {
  const context = document.createElement("canvas").getContext("2d");
  if (!context) return 7;
  context.font = `${size} ${family}`;
  return Math.max(1, context.measureText("W".repeat(10)).width / 10);
}

/** Terminal line endings: xterm moves down without returning otherwise. */
function forTerminal(text: string): string {
  return text.replace(/\r?\n/g, "\r\n");
}

export function ReadOnlyTerminal({ text, label }: { text: string; label: string }) {
  const host = useRef<HTMLDivElement>(null);
  const [mounted, setMounted] = useState(false);
  const lines = text.split("\n").length;
  const rows = Math.max(MIN_ROWS, Math.min(MAX_ROWS, lines));

  useEffect(() => {
    if (!canHostTerminal() || !host.current) return;
    let disposed = false;
    let dispose: (() => void) | undefined;
    void loadXterm()
      .then(({ Terminal }) => {
        if (disposed || !host.current) return;
        const element = host.current;
        const style = getComputedStyle(element);
        const terminal = new Terminal({
          disableStdin: true,
          cursorBlink: false,
          cursorInactiveStyle: "none",
          convertEol: false,
          rows,
          scrollback: 5000,
          fontFamily: style.fontFamily,
          fontSize: Number.parseFloat(style.fontSize) || 12,
          theme: {
            background: token("--surface-subtle", "#f5f5f5"),
            foreground: token("--foreground", "#111111"),
            cursor: "transparent",
            selectionBackground: token("--selection", "#b4d5fe"),
          },
        });
        terminal.open(element);
        // As many columns as the block is wide, in the terminal's own font.
        const columns = Math.max(
          20,
          Math.floor(element.clientWidth / charWidth(style.fontFamily, style.fontSize)),
        );
        terminal.resize(columns, rows);
        terminal.write(forTerminal(text));
        setMounted(true);
        dispose = () => terminal.dispose();
      })
      .catch(() => {
        // The plain block stays: the output is shown either way.
      });
    return () => {
      disposed = true;
      dispose?.();
      setMounted(false);
    };
  }, [text, rows]);

  return (
    <div
      className="code-terminal"
      data-mounted={mounted ? "true" : undefined}
      role="group"
      aria-label={label}
    >
      {/* The terminal draws; the text below is what a screen reader reads. */}
      <div ref={host} className="code-terminal-host" aria-hidden />
      <pre className={mounted ? "code-terminal-text code-sr-only" : "code-terminal-text"}>
        {stripAnsi(text) || t("No output.")}
      </pre>
    </div>
  );
}
