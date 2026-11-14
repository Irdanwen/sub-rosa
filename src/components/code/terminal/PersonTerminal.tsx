import { useEffect, useRef, useState } from "react";
import {
  canHostTerminal,
  cellWidth,
  closePersonTerminal,
  listenPersonTerminal,
  loadXterm,
  openPersonTerminal,
  outputBytes,
  resizePersonTerminal,
  terminalColours,
  watchTheme,
  writePersonTerminal,
} from "../../../lib/code/terminal";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";

/**
 * The person's own terminal in Code mode (lot C2.4): their login shell, in
 * the run's folder, drawn by xterm.js and run by Rust in a pseudo-terminal
 * (ConPTY on Windows). It is theirs, not the assistant's: it runs as them,
 * outside the assistant's sandbox, and the assistant never reads it. The
 * notice above it says so. Its colours follow the theme.
 */
export function PersonTerminal({ folder }: { folder: string }) {
  const host = useRef<HTMLDivElement>(null);
  const [state, setState] = useState<
    | { kind: "starting" }
    | { kind: "open"; shell: string }
    | { kind: "ended"; code: number }
    | { kind: "failed"; message: string }
  >({ kind: "starting" });

  useEffect(() => {
    if (!host.current) return;
    if (!canHostTerminal()) {
      setState({ kind: "failed", message: t("This terminal needs the desktop app.") });
      return;
    }
    let disposed = false;
    const cleanups: (() => void)[] = [];
    void (async () => {
      try {
        const { Terminal } = await loadXterm();
        if (disposed || !host.current) return;
        const element = host.current;
        const style = getComputedStyle(element);
        const terminal = new Terminal({
          cursorBlink: true,
          scrollback: 10000,
          fontFamily: style.fontFamily,
          fontSize: Number.parseFloat(style.fontSize) || 12,
          theme: terminalColours({ cursor: true }),
        });
        terminal.open(element);
        cleanups.push(() => terminal.dispose());
        cleanups.push(
          watchTheme(() => {
            terminal.options.theme = terminalColours({ cursor: true });
          }),
        );
        const size = () => {
          const width = cellWidth(style.fontFamily, style.fontSize);
          const height = (Number.parseFloat(style.fontSize) || 12) * 1.2;
          return {
            cols: Math.max(20, Math.floor(element.clientWidth / width)),
            rows: Math.max(4, Math.floor(element.clientHeight / height)),
          };
        };
        const first = size();
        terminal.resize(first.cols, first.rows);
        let id: string | null = null;
        // What arrives before the open answers: kept, then sorted by id.
        const pending: { id: string; data?: string }[] = [];
        const unlisten = await listenPersonTerminal((output) => {
          if (id === null) {
            pending.push(output);
            return;
          }
          if (output.id !== id) return;
          if (output.data) terminal.write(outputBytes(output.data));
          if (output.exited !== undefined) setState({ kind: "ended", code: output.exited });
        });
        cleanups.push(unlisten);
        if (disposed) return;
        const opened = await openPersonTerminal(folder, first.cols, first.rows);
        id = opened.id;
        for (const early of pending) {
          if (early.id === opened.id && early.data) terminal.write(outputBytes(early.data));
        }
        cleanups.push(() => void closePersonTerminal(opened.id).catch(() => undefined));
        if (disposed) {
          for (const cleanup of cleanups.splice(0)) cleanup();
          return;
        }
        setState({ kind: "open", shell: opened.shell });
        const typing = terminal.onData((data) => {
          void writePersonTerminal(opened.id, data).catch(() => undefined);
        });
        cleanups.push(() => typing.dispose());
        const observer = new ResizeObserver(() => {
          const next = size();
          if (next.cols === terminal.cols && next.rows === terminal.rows) return;
          terminal.resize(next.cols, next.rows);
          void resizePersonTerminal(opened.id, next.cols, next.rows).catch(() => undefined);
        });
        observer.observe(element);
        cleanups.push(() => observer.disconnect());
        terminal.focus();
      } catch (cause) {
        if (!disposed) setState({ kind: "failed", message: messageFromError(cause) });
      }
    })();
    return () => {
      disposed = true;
      for (const cleanup of cleanups.splice(0).reverse()) cleanup();
    };
  }, [folder]);

  return (
    <div className="code-person-terminal" data-state={state.kind}>
      <p className="code-person-terminal-note">
        {t(
          "Your terminal: it runs as you, outside the assistant's sandbox, and the assistant never reads it.",
        )}
      </p>
      <div ref={host} className="code-person-terminal-host" />
      {state.kind === "ended" ? (
        <p className="code-tool-note">
          {t("The shell ended with code {code}.", { code: state.code })}
        </p>
      ) : null}
      {state.kind === "failed" ? (
        <p className="code-tool-note" data-tone="danger" role="alert">
          {state.message}
        </p>
      ) : null}
    </div>
  );
}
