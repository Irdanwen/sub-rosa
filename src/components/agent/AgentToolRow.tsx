import { IconChecklist } from "central-icons/IconChecklist";
import { IconCode } from "central-icons/IconCode";
import { IconConsoleSimple } from "central-icons/IconConsoleSimple";
import { IconFileEdit } from "central-icons/IconFileEdit";
import { IconFileText } from "central-icons/IconFileText";
import { IconGit } from "central-icons/IconGit";
import { IconGithub } from "central-icons/IconGithub";
import { IconGlobe } from "central-icons/IconGlobe";
import { IconHammer } from "central-icons/IconHammer";
import { IconImages1 } from "central-icons/IconImages1";
import { IconMagnifyingGlass } from "central-icons/IconMagnifyingGlass";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { toolRowLabel } from "../../lib/agent-tool-label-text";
import { type ToolActivityKind, toolActivityKind } from "../../lib/agent-tool-labels";
import type { AgentChatPart } from "../../lib/agent-chat-runtime";
import { isKeptOutput, useKeptOutput } from "../../lib/code/guards";
import { t } from "../../lib/i18n";
import { FullOutputLink } from "../code/FullOutput";
import { DotSpinner } from "../DotSpinner";

/*
 * A chat's tool rows, moved out of AgentWorkspace.tsx (its size ratchet) when
 * the run's guards gave a row its "See the full output" link (lot C1.6).
 */

// One glyph per activity family (derived from the human label, see
// toolActivityKind) so a glance reads *what kind* of work is happening — a
// globe for browsing, a magnifier for searching, a pencil for edits — instead
// of the same console mark on every row. Unknown work keeps the console glyph.
const TOOL_ACTIVITY_ICONS: Record<ToolActivityKind, typeof IconConsoleSimple> = {
  command: IconConsoleSimple,
  browse: IconGlobe,
  search: IconMagnifyingGlass,
  "search-images": IconImages1,
  edit: IconFileEdit,
  read: IconFileText,
  images: IconImages1,
  github: IconGithub,
  repo: IconGit,
  tests: IconChecklist,
  build: IconHammer,
  check: IconCode,
  tool: IconConsoleSimple,
};

// A running row shows how long the step has been going, so a slow command reads
// as alive rather than stuck. The clock starts when this client first sees the
// row running (tool events carry no start time) and stops the moment it isn't —
// completed rows drop the timer entirely, so a reloaded transcript never shows
// a bogus "since page load" duration.
function useRunningElapsedLabel(running: boolean): string | null {
  const [now, setNow] = useState(() => Date.now());
  const startRef = useRef<number | null>(null);
  if (running && startRef.current === null) startRef.current = Date.now();
  else if (!running && startRef.current !== null) startRef.current = null;
  useEffect(() => {
    if (!running) return;
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [running]);
  if (!running || startRef.current === null) return null;
  const secs = Math.floor((now - startRef.current) / 1000);
  if (secs < 1) return null;
  if (secs < 60) return `${secs}s`;
  return `${Math.floor(secs / 60)}m ${String(secs % 60).padStart(2, "0")}s`;
}

// Tool activity is collapsed to a single quiet row by default — name + status —
// so the conversation isn't buried under raw tool output (skill dumps, command
// logs). The full output is one click away when the row has a body.
function AgentToolDisclosure({
  name,
  status,
  statusNode,
  text,
  redacted,
  callId,
}: {
  callId?: string;
  name: string;
  status: string;
  statusNode: ReactNode;
  text?: string | null;
  redacted?: boolean;
}) {
  const body = text && text.trim() ? text : null;
  // The runtime kept the whole output in a file: said by the row read back
  // from history, or heard live from the run's guards (lot C1.6).
  const heardKept = useKeptOutput(callId);
  const fullOutput = Boolean(callId) && (heardKept || isKeptOutput(body));
  const running = status === "running";
  const Glyph = TOOL_ACTIVITY_ICONS[toolActivityKind(name)];
  const elapsed = useRunningElapsedLabel(running);
  const summary = (expandable: boolean) => (
    <>
      {/* On hover the tool glyph cross-fades to a plain-text affordance —
       * "+" when closed, "−" when open. Text instead of svg icons: glyphs
       * render on the text baseline grid, so the swap can't hitch a pixel. */}
      <span className="agent-tool-icon">
        <Glyph size={15} className="agent-tool-icon-glyph" />
        {expandable ? (
          <>
            <span className="agent-tool-icon-expand">+</span>
            <span className="agent-tool-icon-minimize">−</span>
          </>
        ) : null}
      </span>
      {/* The live row shimmers its name (same sweep as "Thinking") so the eye
       * lands on what's happening now; done rows read as quiet muted text. */}
      {/* Past tense once it is over: the label was minted while the step ran
       * and kept saying "now" forever after. */}
      <span className={running ? "agent-tool-name text-shimmer" : "agent-tool-name"}>
        {toolRowLabel(name, running)}
      </span>
      {elapsed ? <span className="agent-tool-elapsed">{elapsed}</span> : null}
      {statusNode}
      {redacted ? <span className="agent-redacted">{t("Redacted")}</span> : null}
    </>
  );
  if (!body && !fullOutput) {
    return (
      <div className="agent-tool-disclosure agent-tool-disclosure-static" data-status={status}>
        {summary(false)}
      </div>
    );
  }
  return (
    <details className="agent-tool-disclosure" data-status={status}>
      <summary>{summary(true)}</summary>
      {body ? <div className="agent-tool-output">{body}</div> : null}
      {callId && fullOutput ? <FullOutputLink toolCallId={callId} /> : null}
    </details>
  );
}

export function AgentToolPartRow({ part }: { part: Extract<AgentChatPart, { type: "tool" }> }) {
  return (
    <AgentToolDisclosure
      callId={part.id}
      name={part.name}
      status={part.status}
      text={part.text}
      statusNode={
        part.status === "running" ? (
          <span
            className="agent-tool-spinner"
            role="status"
            aria-label={t("Running")}
            title={t("Running")}
          >
            <DotSpinner />
          </span>
        ) : part.status === "failed" ? (
          <span className="agent-tool-live-status" data-status="failed">
            {t("Failed")}
          </span>
        ) : null
      }
    />
  );
}
