import { useEffect, useRef, useState } from "react";
import {
  canHostTerminal,
  cellWidth,
  loadXterm,
  terminalColours,
  watchTheme,
} from "../../../lib/code/terminal";
import { stripAnsi } from "../../../lib/code/tool-events";
import { t } from "../../../lib/i18n";

/**
 * A shell's output in a terminal that only reads (lot C2.1): xterm.js (MIT),
 * loaded on first use so the chat's bundle does not carry it, with no input
 * at all (`disableStdin`). Its colours follow the theme, light or dark, as it
 * changes (lot C2.4). Until xterm is there, and where it cannot run (a test
 * DOM), the same text is a plain block, which also stays for screen readers.
 */

/** The most rows the terminal shows before it scrolls. */
const MAX_ROWS = 16;
const MIN_ROWS = 3;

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
          theme: terminalColours({ cursor: false }),
        });
        terminal.open(element);
        // As many columns as the block is wide, in the terminal's own font.
        const columns = Math.max(
          20,
          Math.floor(element.clientWidth / cellWidth(style.fontFamily, style.fontSize)),
        );
        terminal.resize(columns, rows);
        terminal.write(forTerminal(text));
        const unwatch = watchTheme(() => {
          terminal.options.theme = terminalColours({ cursor: false });
        });
        setMounted(true);
        dispose = () => {
          unwatch();
          terminal.dispose();
        };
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
    <div className="code-terminal" data-mounted={mounted ? "true" : undefined}>
      <span className="code-sr-only">{label}</span>
      {/* The terminal draws; the text below is what a screen reader reads. */}
      <div ref={host} className="code-terminal-host" aria-hidden />
      <pre className={mounted ? "code-terminal-text code-sr-only" : "code-terminal-text"}>
        {stripAnsi(text) || t("No output.")}
      </pre>
    </div>
  );
}
