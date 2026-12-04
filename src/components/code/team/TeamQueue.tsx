import { t } from "../../../lib/i18n";
import {
  formatUsd,
  latestLine,
  linesOf,
  outcomeLabel,
  phaseLabel,
  TEAM_MAX_REPRISES,
  type TeamCard,
  type TeamView,
} from "../../../lib/code/team";

/** What a card's status word says, as the rows keep it. */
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

/** The reprise a card is on, read from its lines. */
export function repriseOf(view: TeamView, taskId: string): number {
  return linesOf(view, taskId).reduce((most, line) => Math.max(most, line.attempt), 0);
}

/**
 * The queue of the tasks: one row per card, with what its rows say now. It
 * names no next step and decides nothing. Read-only on the phone as well
 * (`readOnly` only changes what a row offers, never what it shows).
 */
export function TeamQueue({
  view,
  selected,
  onSelect,
}: {
  view: TeamView;
  selected: string | null;
  onSelect?: (taskId: string) => void;
}) {
  return (
    <section className="team-queue" aria-label={t("Tasks")}>
      <h3 className="team-heading">{t("Tasks")}</h3>
      <ol className="team-tasks">
        {view.cards.map((card: TeamCard) => {
          const line = latestLine(view, card.id);
          const reprise = repriseOf(view, card.id);
          const body = (
            <>
              <span className="team-task-title">
                {card.position + 1} · {card.title}
              </span>
              <span className="team-task-state">
                {statusLabel(card.status)}
                {line
                  ? ` · ${phaseLabel(line.phase)} · ${outcomeLabel(line.outcome, line.neverStarted)}`
                  : ""}
              </span>
              <span className="team-task-meta">
                {card.checkKind}
                {reprise > 0
                  ? ` · ${t("retry {n} of {max}", { n: reprise, max: TEAM_MAX_REPRISES })}`
                  : ""}
                {` · ${formatUsd(card.spentUsd)} / ${formatUsd(card.budgetUsd)}`}
              </span>
            </>
          );
          return (
            <li key={card.id} data-status={card.status} data-selected={selected === card.id}>
              {onSelect ? (
                <button
                  type="button"
                  className="team-task"
                  aria-pressed={selected === card.id}
                  onClick={() => onSelect(card.id)}
                >
                  {body}
                </button>
              ) : (
                <div className="team-task">{body}</div>
              )}
            </li>
          );
        })}
      </ol>
    </section>
  );
}
