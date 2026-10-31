import "../../styles/code-guards.css";
import { IconArrowsRepeat } from "central-icons/IconArrowsRepeat";
import { IconCrossSmall } from "central-icons/IconCrossSmall";
import { IconExclamationCircle } from "central-icons/IconExclamationCircle";
import { type FormEvent, useState } from "react";
import {
  formatUsd,
  type RunGuardCard,
  type RunGuardStatus,
  useRunGuard,
} from "../../lib/code/guards";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";

/**
 * A Code mode run's guards in the chat's session bar (lot C1.6): the run
 * budget, what the run spent against it and a way to change it, and the cards
 * the guards raise (a repeated call refused, the budget reached). The run bar
 * of lot C2.5 will hold the budget; until then it sits beside Code mode's
 * buttons.
 */
export function RunGuards({ sessionId }: { sessionId: string }) {
  const { status, cards, setBudget, dismiss } = useRunGuard(sessionId, true);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const [error, setError] = useState<string | null>(null);
  if (!status) return null;

  const open = () => {
    setDraft(status.budgetUsd.toFixed(2));
    setError(null);
    setEditing(true);
  };
  const save = (event: FormEvent) => {
    event.preventDefault();
    const value = Number(draft.replace(",", "."));
    if (!Number.isFinite(value) || value <= 0 || value > 100) {
      setError(t("Enter a budget above $0 and at most $100."));
      return;
    }
    void setBudget(value)
      .then(() => setEditing(false))
      .catch((cause) => setError(messageFromError(cause)));
  };

  const { label, title } = budgetText(status);
  return (
    <span className="code-guards">
      {editing ? (
        <form className="code-guards-budget-form" onSubmit={save}>
          <label className="code-guards-budget-label">
            {t("Run budget in dollars")}
            <input
              className="code-guards-budget-input"
              type="text"
              inputMode="decimal"
              value={draft}
              aria-invalid={error ? true : undefined}
              onChange={(event) => setDraft(event.target.value)}
            />
          </label>
          <button type="submit" className="code-mode-toggle">
            {t("Save")}
          </button>
          <button type="button" className="code-mode-toggle" onClick={() => setEditing(false)}>
            {t("Cancel")}
          </button>
          {error ? (
            <span className="code-guards-error" role="alert">
              {error}
            </span>
          ) : null}
        </form>
      ) : (
        <button
          type="button"
          className="code-mode-toggle code-guards-budget"
          data-reached={status.reached ? "true" : undefined}
          data-metering={status.metering}
          title={title}
          onClick={open}
        >
          {label}
        </button>
      )}
      {cards.length ? (
        <span className="code-guards-cards">
          {cards.map((card, index) => (
            <GuardCard
              // Cards only come and go at the ends; the position is stable.
              // biome-ignore lint/suspicious/noArrayIndexKey: see above
              key={index}
              card={card}
              onDismiss={() => dismiss(index)}
            />
          ))}
        </span>
      ) : null}
    </span>
  );
}

/** The budget button's words: what is known of the spending, said as it is
 * known (measured, estimated, or not at all), never more. */
function budgetText(status: RunGuardStatus): { label: string; title: string } {
  const spent = formatUsd(status.spentUsd);
  const budget = formatUsd(status.budgetUsd);
  switch (status.metering) {
    case "estimated":
      return {
        label: t("≈ {spent} of {budget}", { spent, budget }),
        title: t(
          "This rail does not report usage, so this run's spending is estimated from the text sent and received, not what was billed. Change the budget.",
        ),
      };
    case "unmetered":
      return {
        label: t("Budget not applied"),
        title: t(
          "This rail does not report usage, so the {budget} run budget is not applied. Change the budget.",
          { budget },
        ),
      };
    case "unpriced":
      return {
        label: t("Budget not applied"),
        title: t(
          "No price is published for this model, so the {budget} run budget is not applied. Change the budget.",
          { budget },
        ),
      };
    case "pricesUnavailable":
      return {
        label: t("{spent} of {budget}", { spent, budget }),
        title: t(
          "The prices cannot be read right now; spending is counted once they are back. Change the budget.",
        ),
      };
    default:
      return {
        label: t("{spent} of {budget}", { spent, budget }),
        title: t("This run spent {spent} of its {budget} budget. Change the budget.", {
          spent,
          budget,
        }),
      };
  }
}

function GuardCard({ card, onDismiss }: { card: RunGuardCard; onDismiss: () => void }) {
  const { title, body } = cardText(card);
  const Icon = card.kind === "loop" ? IconArrowsRepeat : IconExclamationCircle;
  return (
    <span className="code-guards-card" role="status">
      <Icon size={14} aria-hidden className="code-guards-card-icon" />
      <span className="code-guards-card-text">
        <span className="code-guards-card-title">{title}</span>
        <span className="code-guards-card-body">{body}</span>
      </span>
      <button
        type="button"
        className="code-guards-card-dismiss"
        aria-label={t("Dismiss")}
        title={t("Dismiss")}
        onClick={onDismiss}
      >
        <IconCrossSmall size={14} aria-hidden />
      </button>
    </span>
  );
}

function cardText(card: RunGuardCard): { title: string; body: string } {
  if (card.kind === "loop") {
    const title = t("The assistant repeats the same action");
    if (card.engine) {
      return {
        title,
        body: t("The assistant's own guard stopped it after {count} identical calls to {tool}.", {
          tool: card.tool,
          count: card.count,
        }),
      };
    }
    return {
      title,
      body: card.stopped
        ? t(
            "It called {tool} {count} times in a row with the same arguments, even after it was refused, so the turn was stopped.",
            { tool: card.tool, count: card.count },
          )
        : t(
            "It called {tool} {count} times in a row with the same arguments. That call did not run, and the assistant was asked to change its approach.",
            { tool: card.tool, count: card.count },
          ),
    };
  }
  if (card.kind === "budget") {
    return {
      title: t("Run budget reached"),
      body: t(
        "This run spent {spent} of its {budget} budget. The assistant can no longer use tools and was asked to say what is left to do; if it keeps going, the turn is stopped. Raise the budget to go on.",
        { spent: formatUsd(card.spentUsd), budget: formatUsd(card.budgetUsd) },
      ),
    };
  }
  if (card.kind === "unmetered") {
    return {
      title: t("Run budget not applied"),
      body: t("This rail does not report usage, so the run budget cannot stop the run."),
    };
  }
  if (card.kind === "estimated") {
    return {
      title: t("Run budget estimated"),
      body: t(
        "This rail does not report usage, so spending is estimated from the text sent and received. The amount is not what was billed.",
      ),
    };
  }
  if (card.kind === "pricesUnavailable") {
    return {
      title: t("Prices unavailable"),
      body: t(
        "The prices cannot be read right now. Spending is counted once they are back, and the app tries again.",
      ),
    };
  }
  return {
    title: t("Run budget not applied"),
    body: t("No price is published for this model, so the run budget cannot stop the run."),
  };
}
