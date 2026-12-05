import { useTeamTurnState } from "../../../lib/code/team-turns";
import { t } from "../../../lib/i18n";

/**
 * The team's place in the Code space (ADR-0153, lot C7.6): what this
 * window's team turns are doing now, read from the window's own turn state
 * (`useTeamTurnState`), never from a clock. While no turn is asked of this
 * window nothing is drawn; a team itself opens from its chat's dock (the
 * Team tab), where it is started, followed and stopped.
 */
export function TeamSpaceEntry() {
  const { running, unmade } = useTeamTurnState();
  if (running.length === 0 && unmade.length === 0) return null;
  return (
    <div className="code-space-folder">
      <div className="code-space-folder-head">
        <span className="code-space-folder-name">{t("Team")}</span>
      </div>
      <p className="team-note" role="status" data-tone={unmade.length > 0 ? "warning" : undefined}>
        {unmade.length > 0
          ? t(
              "This window cannot make the team's turns, so the team waits. Nothing was billed for them.",
            )
          : t("The team is working.")}
      </p>
    </div>
  );
}
