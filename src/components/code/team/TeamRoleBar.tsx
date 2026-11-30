import { t } from "../../../lib/i18n";
import {
  compositionLabel,
  formatUsd,
  privacyOf,
  roleCost,
  roleLabel,
  TEAM_ROLES,
  totals,
  type TeamSeat,
  type TeamView,
} from "../../../lib/code/team";
import type { VeniceModelDto } from "../../../lib/tauri";

/** The seats of a role, as the loop froze them. */
function seatsOf(seats: TeamSeat[], role: string) {
  return seats.filter((seat) => seat.role === role);
}

/**
 * The bar of the roles (plan section 8): each role with its model, what the
 * catalog declares of that model's privacy, and what it has cost against its
 * cap. A call in flight is shown as held back; a call that never came back
 * is said to have maybe been billed, in the total.
 */
export function TeamRoleBar({
  view,
  catalog,
}: {
  view: TeamView;
  catalog: VeniceModelDto[] | null;
}) {
  const sum = totals(view);
  return (
    <section className="team-bar" aria-label={t("Roles of the team")}>
      <ul className="team-roles">
        {TEAM_ROLES.map((role) => {
          const seats = seatsOf(view.seats, role);
          if (seats.length === 0) return null;
          const cost = roleCost(view, role);
          return (
            <li key={role} className="team-role" data-role={role}>
              <span className="team-role-name">{roleLabel(role)}</span>
              {seats.map((seat) => {
                const privacy = privacyOf(seat.model, catalog);
                return (
                  <span key={seat.model} className="team-role-model">
                    <span className="team-model">{seat.model}</span>
                    <span
                      className="team-privacy"
                      data-known={privacy.known}
                      title={privacy.description}
                    >
                      {privacy.label}
                    </span>
                  </span>
                );
              })}
              <span className="team-role-cost">
                {t("{spent} of {cap}", { spent: formatUsd(cost.spent), cap: formatUsd(cost.cap) })}
                {cost.reserved > 0 ? (
                  <span className="team-held">
                    {t("{held} held for a call", { held: formatUsd(cost.reserved) })}
                  </span>
                ) : null}
              </span>
            </li>
          );
        })}
      </ul>
      <p className="team-total">
        <span className="team-composition">{compositionLabel(view.composition)}</span>
        <span>
          {t("{spent} of {cap}", { spent: formatUsd(sum.spent), cap: formatUsd(sum.cap) })}
        </span>
        {sum.maybeBilled > 0 ? (
          <span className="team-maybe" data-tone="warning">
            {t("{amount} may have been billed for calls that never came back", {
              amount: formatUsd(sum.maybeBilled),
            })}
          </span>
        ) : null}
      </p>
    </section>
  );
}
