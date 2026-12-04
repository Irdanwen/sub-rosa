import { useState } from "react";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import {
  linesOf,
  outcomeLabel,
  phaseLabel,
  roleLabel,
  type TeamLane,
  type TeamLine,
  type TeamView,
  teamLane,
} from "../../../lib/code/team";
import { UntrustedText } from "./UntrustedText";

function shortPrint(print: string): string {
  return print.length > 8 ? `${print.slice(0, 4)}...${print.slice(-3)}` : print;
}

/** One folded lane: its summary is what the rows say, and its text is read
 * only when the person opens it. No motion: it opens at once. */
function Lane({ title, summary, lines }: { title: string; summary: string; lines: TeamLine[] }) {
  const [open, setOpen] = useState(false);
  const [lanes, setLanes] = useState<TeamLane[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const toggle = async () => {
    const next = !open;
    setOpen(next);
    if (next && !lanes) {
      try {
        setLanes(await Promise.all(lines.map((line) => teamLane(line.id))));
      } catch (cause) {
        setError(messageFromError(cause));
      }
    }
  };
  return (
    <section className="team-lane" data-open={open}>
      <button
        type="button"
        className="team-lane-head"
        aria-expanded={open}
        onClick={() => void toggle()}
      >
        <span className="team-lane-title">{title}</span>
        <span className="team-lane-summary">{summary}</span>
        <span className="team-lane-state">{open ? t("Fold") : t("Open")}</span>
      </button>
      {open ? (
        <div className="team-lane-body">
          {error ? (
            <p className="team-note" data-tone="danger" role="alert">
              {error}
            </p>
          ) : null}
          {lanes?.map((lane) => (
            <div key={lane.id} className="team-lane-turn">
              <p className="team-note">
                {roleLabel(lane.role)} · {phaseLabel(lane.phase)} ·{" "}
                {outcomeLabel(lane.outcome, lane.neverStarted)}
              </p>
              {lane.reply ? <UntrustedText text={lane.reply} /> : null}
              {lane.failing ? <UntrustedText text={lane.failing} className="team-failing" /> : null}
              {lane.reasons ? <UntrustedText text={lane.reasons} /> : null}
              {lane.why ? <UntrustedText text={lane.why} /> : null}
            </div>
          ))}
        </div>
      ) : null}
    </section>
  );
}

/**
 * The coder's lane and the checks' lane of a task, folded (plan section 8):
 * the work stays out of the way, and can be opened.
 */
export function TeamLanes({ view, taskId }: { view: TeamView; taskId: string }) {
  const coder = linesOf(view, taskId, "builder");
  const checks = linesOf(view, taskId).filter(
    (line) => line.phase === "checks" || line.phase === "control",
  );
  const lastCoder = coder[coder.length - 1];
  const adopted = [...checks].reverse().find((line) => line.batch);
  const lastCheck = checks[checks.length - 1];
  return (
    <div className="team-lanes">
      {lastCoder ? (
        <Lane
          title={t("Coder")}
          summary={`${outcomeLabel(lastCoder.outcome, lastCoder.neverStarted)} · ${t("{n} turns", { n: coder.length })}`}
          lines={coder.slice(-3)}
        />
      ) : null}
      {lastCheck ? (
        <Lane
          title={t("Checks")}
          summary={`${outcomeLabel(lastCheck.outcome, lastCheck.neverStarted)}${
            adopted ? ` · ${t("print {print}", { print: shortPrint(adopted.batch) })}` : ""
          }`}
          lines={checks.slice(-4)}
        />
      ) : null}
    </div>
  );
}
