import "../../../../styles/code-team.css";
import { t } from "../../../../lib/i18n";
import { formatUsd, parseTeamView, totals, waitingFor } from "../../../../lib/code/team";
import { TeamQueue } from "../../../code/team/TeamQueue";
import { UntrustedText } from "../../../code/team/UntrustedText";

/**
 * A team's queue on the phone (lot C7.6): the same queue, read only. The
 * phone has no orchestrator and no command on the team's rows: it shows
 * what the run's mirror carries and answers nothing, so a question of the
 * pilot is read here and answered on the computer. A digest it cannot read
 * whole is not shown in part (the desktop's rule, kept): the phone says so.
 *
 * Today the run mirror carries no team column (ADR-0130's closed list), so
 * this screen is reached only by a mirror that names one; adding the column
 * is a wire change behind ADR-0110's version gate, not made here.
 */
export function TeamPhone({ team }: { team: unknown }) {
  const view = parseTeamView(team);
  if (!view) {
    return (
      <p className="code-phone-card-note" role="status">
        {t("This team's state cannot be read on the phone. Open the run on your computer.")}
      </p>
    );
  }
  const sum = totals(view);
  const waiting = waitingFor(view);
  const question =
    waiting?.kind === "answer" ? view.cards.find((card) => card.id === waiting.taskId) : null;
  const open = question?.log.filter((entry) => entry.kind === "question").at(-1);
  return (
    <section className="team-phone" aria-label={t("Team")}>
      <p className="team-total">
        <span>
          {t("{spent} of {cap}", { spent: formatUsd(sum.spent), cap: formatUsd(sum.cap) })}
        </span>
        {sum.maybeBilled > 0 ? (
          <span className="team-maybe">
            {t("{amount} may have been billed for calls that never came back", {
              amount: formatUsd(sum.maybeBilled),
            })}
          </span>
        ) : null}
      </p>
      <TeamQueue view={view} selected={null} />
      {open ? (
        <div className="team-bubble" data-author="lead">
          <span className="team-author">{t("The pilot asks")}</span>
          <UntrustedText text={open.text} />
          <p className="team-note">{t("Answer on your computer.")}</p>
        </div>
      ) : null}
    </section>
  );
}
