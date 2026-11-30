import "../../../../styles/code-team.css";
import { t } from "../../../../lib/i18n";
import {
  formatUsd,
  outcomeLabel,
  parseTeamDigest,
  phaseLabel,
  TEAM_MAX_REPRISES,
  type TeamPhase,
} from "../../../../lib/code/team";
import { UntrustedText } from "../../../code/team/UntrustedText";

const PHASES = ["interview", "mandate", "checks", "code", "control", "decision", "finish"];

function statusLabel(status: string): string {
  switch (status) {
    case "pending":
      return t("Waiting");
    case "checks":
      return t("Writing checks");
    case "building":
      return t("Coding");
    case "checking":
      return t("Checking");
    case "done":
      return t("Done");
    case "failed":
      return t("Failed");
    case "paused":
      return t("Waiting for the pilot");
    default:
      return status;
  }
}

/**
 * A team's queue on the phone (lot C7.6): the same queue, read only. The
 * phone has no orchestrator, and the run's remote gestures (ADR-0130, C6.3)
 * are a message to the run's chat and the approval of a request: neither is
 * an answer to a task's question, so a question of the pilot is read here and
 * answered on the computer. The digest comes from the run mirror's `team`
 * column and is read whole or not at all: a digest this build does not read
 * (a later version, a key it does not know) is said, never shown in part.
 */
export function TeamPhone({ team }: { team: unknown }) {
  const digest = parseTeamDigest(team);
  if (!digest) {
    return (
      <p className="code-phone-card-note" role="status">
        {t("This team's state cannot be read on the phone. Open the run on your computer.")}
      </p>
    );
  }
  return (
    <section className="team-phone" aria-label={t("Team")}>
      <p className="team-total">
        <span>
          {t("{spent} of {cap}", { spent: formatUsd(digest.spent), cap: formatUsd(digest.cap) })}
        </span>
        {digest.maybe > 0 ? (
          <span className="team-maybe">
            {t("{amount} may have been billed for calls that never came back", {
              amount: formatUsd(digest.maybe),
            })}
          </span>
        ) : null}
      </p>
      <h3 className="team-heading">{t("Tasks")}</h3>
      <ol className="team-tasks">
        {digest.tasks.map((task) => (
          <li key={task.n} data-status={task.status}>
            <div className="team-task">
              <span className="team-task-title">
                {task.n} · {task.title}
              </span>
              <span className="team-task-state">
                {statusLabel(task.status)}
                {PHASES.includes(task.phase)
                  ? ` · ${phaseLabel(task.phase as TeamPhase)} · ${outcomeLabel(task.outcome)}`
                  : ""}
              </span>
              <span className="team-task-meta">
                {task.kind}
                {task.retry > 0
                  ? ` · ${t("retry {n} of {max}", { n: task.retry, max: TEAM_MAX_REPRISES })}`
                  : ""}
                {` · ${formatUsd(task.spent)} / ${formatUsd(task.budget)}`}
              </span>
            </div>
          </li>
        ))}
      </ol>
      {digest.ask ? (
        <div className="team-bubble" data-author="lead">
          <span className="team-author">{t("The pilot asks")}</span>
          <UntrustedText text={digest.ask.text} />
          <p className="team-note">{t("Answer on your computer.")}</p>
        </div>
      ) : null}
    </section>
  );
}
