import { useCallback, useEffect, useState } from "react";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import {
  compositionLabel,
  formatUsd,
  privacyOf,
  roleLabel,
  TEAM_ROLES,
  type TeamCard,
  type TeamPreview,
  type TeamRoster,
  teamCards,
  teamCardsCreate,
  teamModelCatalog,
  teamQuote,
  teamRoster,
  teamStart,
} from "../../../lib/code/team";
import { ensureTeamLease } from "../../../lib/code/team-lease";
import { useTeamTurnState } from "../../../lib/code/team-turns";
import { errorCode } from "../../../lib/code/timeline";
import type { VeniceModelDto } from "../../../lib/tauri";
import { UntrustedText } from "./UntrustedText";

const COMPOSITIONS = ["confidential", "power"] as const;

/**
 * Before the team leaves (plan section 8): the cards, the roster of the
 * chosen composition with each model's declared privacy, and the quote by
 * role. The start is offered only once that quote is on screen, and a quote
 * above the cards' budgets needs the person's explicit yes. A team without
 * a way to make its turns in this window is not offered at all.
 */
export function TeamStart({ mandateId, onStarted }: { mandateId: string; onStarted: () => void }) {
  const [cards, setCards] = useState<TeamCard[] | null>(null);
  const [composition, setComposition] = useState<string>("confidential");
  const [roster, setRoster] = useState<TeamRoster | null>(null);
  const [preview, setPreview] = useState<TeamPreview | null>(null);
  const [catalog, setCatalog] = useState<VeniceModelDto[] | null>(null);
  const [accepted, setAccepted] = useState(false);
  const [proposal, setProposal] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { available } = useTeamTurnState();

  const load = useCallback(async () => {
    setError(null);
    setPreview(null);
    setAccepted(false);
    try {
      const rows = await teamCards(mandateId);
      setCards(rows);
      setRoster(await teamRoster(composition));
      if (rows.length > 0) setPreview(await teamQuote(mandateId, composition));
    } catch (cause) {
      setError(messageFromError(cause));
    }
  }, [mandateId, composition]);

  useEffect(() => {
    void load();
  }, [load]);
  useEffect(() => {
    void teamModelCatalog().then(setCatalog);
  }, []);

  const start = async () => {
    if (!preview) return;
    setBusy(true);
    setError(null);
    try {
      // The listener first, then the lease: the desktop sends no turn to a
      // window that has not said it listens.
      await ensureTeamLease();
      await teamStart(mandateId, composition, preview.overBudget && accepted);
      onStarted();
    } catch (cause) {
      setError(
        errorCode(cause) === "code_team_no_surface"
          ? t(
              "No window is listening for the team's turns yet. Nothing was reserved: try again in a moment.",
            )
          : messageFromError(cause),
      );
    } finally {
      setBusy(false);
    }
  };

  const canStart = available && preview !== null && !busy && (!preview.overBudget || accepted);

  return (
    <section className="team-start" aria-label={t("Start a team")}>
      <h3 className="team-heading">{t("Start a team")}</h3>
      <div className="team-compositions">
        {COMPOSITIONS.map((id) => (
          <button
            key={id}
            type="button"
            aria-pressed={composition === id}
            className="team-choice"
            onClick={() => setComposition(id)}
          >
            {compositionLabel(id)}
          </button>
        ))}
      </div>
      {roster ? (
        <ul className="team-roles" aria-label={t("Roster")}>
          {TEAM_ROLES.map((role) => {
            const seats = roster.seats.filter((seat) => seat.role === role);
            if (seats.length === 0) return null;
            return (
              <li key={role} className="team-role" data-role={role}>
                <span className="team-role-name">{roleLabel(role)}</span>
                {seats.map((seat) => {
                  const privacy = privacyOf(seat.model, catalog);
                  return (
                    <span key={seat.slot} className="team-role-model">
                      <span className="team-model">{seat.model}</span>
                      <span
                        className="team-privacy"
                        data-known={privacy.known}
                        title={privacy.description}
                      >
                        {privacy.label}
                      </span>
                      {seat.planned ? (
                        <span className="team-replaced" role="note">
                          {seat.plannedReason === "not_private"
                            ? t(
                                "{model} takes this seat: {planned} is no longer declared private by the operator.",
                                { model: seat.model, planned: seat.planned },
                              )
                            : t("{model} takes this seat: {planned} is not served any more.", {
                                model: seat.model,
                                planned: seat.planned,
                              })}
                        </span>
                      ) : null}
                    </span>
                  );
                })}
                {preview?.quote.perRole[role] !== undefined ? (
                  <span className="team-role-cost">{formatUsd(preview.quote.perRole[role])}</span>
                ) : null}
              </li>
            );
          })}
        </ul>
      ) : null}
      {cards && cards.length === 0 ? (
        <form
          className="team-form"
          onSubmit={(event) => {
            event.preventDefault();
            if (!proposal.trim()) return;
            setBusy(true);
            teamCardsCreate(mandateId, proposal)
              .then(() => {
                setProposal("");
                return load();
              })
              .catch((cause) => setError(messageFromError(cause)))
              .finally(() => setBusy(false));
          }}
        >
          <label className="team-label" htmlFor="team-proposal">
            {t("The pilot's cards")}
          </label>
          <textarea
            id="team-proposal"
            className="team-input"
            rows={5}
            value={proposal}
            onChange={(event) => setProposal(event.target.value)}
          />
          <button type="submit" className="btn btn-secondary" disabled={busy || !proposal.trim()}>
            {t("Make the cards")}
          </button>
        </form>
      ) : null}
      {cards && cards.length > 0 ? (
        <ol className="team-tasks" aria-label={t("Tasks")}>
          {cards.map((card) => (
            <li key={card.id}>
              <span className="team-task-title">
                {card.position + 1} · {card.title}
              </span>
              <UntrustedText text={card.objective} max={240} />
              <span className="team-task-meta">
                {card.checkKind} · {formatUsd(card.budgetUsd)}
              </span>
            </li>
          ))}
        </ol>
      ) : null}
      {preview ? (
        <div className="team-quote" role="status">
          <p>
            {t("Estimate: {total}, to be measured. The cards allow {budget}.", {
              total: formatUsd(preview.quote.totalUsd),
              budget: formatUsd(preview.budgetUsd),
            })}
          </p>
          <p className="team-note">
            {t("A retry adds about {amount}.", { amount: formatUsd(preview.quote.repriseUsd) })}
          </p>
          <p className="team-note">
            {t(
              "The team treats this folder as not approved: language servers stay off and git runs without the folder's own settings, whatever you decided for a chat in Code mode.",
            )}
          </p>
          {preview.overBudget ? (
            <label className="team-check">
              <input
                type="checkbox"
                checked={accepted}
                onChange={(event) => setAccepted(event.target.checked)}
              />
              {t("I accept an estimate above the cards' budgets")}
            </label>
          ) : null}
        </div>
      ) : null}
      {!available ? (
        <p className="team-note" data-tone="warning" role="status">
          {t("This window cannot make the team's turns yet, so a team cannot start here.")}
        </p>
      ) : null}
      {error ? (
        <p className="team-note" data-tone="danger" role="alert">
          {error}
        </p>
      ) : null}
      <button
        type="button"
        className="btn btn-secondary"
        disabled={!canStart}
        onClick={() => void start()}
      >
        {t("Start the team")}
      </button>
    </section>
  );
}
