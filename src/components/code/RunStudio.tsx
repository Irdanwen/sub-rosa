import "../../styles/code-studio.css";
import { IconImages1 } from "central-icons/IconImages1";
import { IconShieldBreak } from "central-icons/IconShieldBreak";
import { useState } from "react";
import { formatUsd } from "../../lib/code/guards";
import {
  answerCodeStudio,
  type StudioCard,
  type StudioOutcome,
  useStudioCards,
} from "../../lib/code/studio";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";

/**
 * A run's Studio requests in the chat's session bar (lot C8.9, ADR-0148):
 * each card says what the run asks the Studio for, with which model, for
 * what price, and where the files go. Nothing is spent until the person
 * chooses Generate; the files then arrive as changes to review.
 */
export function RunStudio({ sessionId }: { sessionId: string }) {
  const { cards, outcomes, refresh } = useStudioCards(sessionId);
  const [dismissed, setDismissed] = useState<ReadonlySet<string>>(new Set());
  const shown = outcomes.filter((outcome) => !dismissed.has(outcome.id));
  if (!cards.length && !shown.length) return null;
  return (
    <span className="code-studio">
      <span className="code-studio-cards">
        {cards.map((card) => (
          <StudioRequest key={card.id} card={card} onGone={refresh} />
        ))}
        {shown.map((outcome) => (
          <StudioEnded
            key={outcome.id}
            outcome={outcome}
            onDismiss={() => setDismissed((now) => new Set(now).add(outcome.id))}
          />
        ))}
      </span>
    </span>
  );
}

/** How a request ended, in the app's words (never the operator's). */
function StudioEnded({ outcome, onDismiss }: { outcome: StudioOutcome; onDismiss: () => void }) {
  const price = formatUsd(outcome.costUsd);
  const files = outcome.replaces.join(", ");
  return (
    <section className="code-studio-card code-studio-outcome" aria-label={t("Studio request")}>
      <span className="code-studio-card-body">{endedSentence(outcome, price)}</span>
      {outcome.kind === "made" && outcome.replaces.length ? (
        <span className="code-studio-card-body">{t("It replaced: {files}.", { files })}</span>
      ) : null}
      {outcome.overstated ? (
        <span className="code-studio-card-body">
          {t(
            "The operator stated a cost far above the quote: the quote is counted in the run's budget instead.",
          )}
        </span>
      ) : null}
      {(outcome.kind === "changed" || outcome.kind === "blocked") && outcome.replaces.length ? (
        <span className="code-studio-card-body">
          {t("Now it would replace: {files}.", { files })}
        </span>
      ) : null}
      <span className="code-studio-card-actions">
        <button type="button" className="code-mode-toggle" onClick={onDismiss}>
          {t("Dismiss")}
        </button>
      </span>
    </section>
  );
}

function endedSentence(outcome: StudioOutcome, price: string): string {
  switch (outcome.kind) {
    case "made":
      return outcome.count === 1
        ? t("Made with {model} for {price}. {path} is ready to review.", {
            model: outcome.model,
            price,
            path: outcome.path,
          })
        : t("Made with {model} for {price}. {count} files are in {path}, ready to review.", {
            model: outcome.model,
            price,
            count: outcome.count,
            path: outcome.path,
          });
    case "refused":
      return t("The Studio refused the request. Nothing was written and nothing was charged.");
    case "unconfirmed":
      return t(
        "The request left but the Studio never confirmed it: the operator may have charged {price}, which is counted in the run's budget. Nothing was written.",
        { price },
      );
    case "blocked":
      return outcome.costUsd > 0
        ? t(
            "Something stands where the Studio writes (a folder, a link, a file, or a read-only or locked place). Nothing was written. The picture ({price}) is kept: clear the place, and the assistant will ask again with no new charge.",
            { price },
          )
        : t(
            "Something stands where the Studio writes (a folder, a link, a file, or a read-only or locked place): nothing was sent and nothing was charged. Clear the place, and the assistant will ask again.",
          );
    case "changed":
      return outcome.costUsd > 0
        ? t(
            "The files to replace changed while the picture was made. Nothing was written. The picture ({price}) is kept: the assistant will ask again, you will see the new list, and writing it costs nothing more.",
            { price },
          )
        : t(
            "The files to replace changed after you chose Generate, so nothing was sent. The assistant will ask again, and you will see the new list.",
          );
    default:
      return t("The Studio could not make the files. Nothing was written. Charged: {price}.", {
        price,
      });
  }
}

function StudioRequest({ card, onGone }: { card: StudioCard; onGone: () => void }) {
  const [busy, setBusy] = useState<"generate" | "decline" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const price = formatUsd(card.priceUsd);
  const answer = (generate: boolean) => {
    setBusy(generate ? "generate" : "decline");
    setError(null);
    void answerCodeStudio(card.id, generate)
      .catch((cause) => {
        setError(messageFromError(cause));
        onGone();
      })
      .finally(() => setBusy(null));
  };
  return (
    <section className="code-studio-card" aria-label={titleOf(card)}>
      <span className="code-studio-card-head">
        <IconImages1 size={14} aria-hidden className="code-studio-card-icon" />
        <span className="code-studio-card-title">{titleOf(card)}</span>
      </span>
      <span className="code-studio-card-body">
        {card.files.length === 1
          ? t(
              "{model} makes it for about {price}, counted in the run's budget. It writes {path}, which you review like any other change.",
              { model: card.model, price, path: card.path },
            )
          : t(
              "{model} makes it for about {price}, counted in the run's budget. It writes {count} files in {path}, which you review like any other change.",
              { model: card.model, price, count: card.files.length, path: card.path },
            )}
      </span>
      {card.keptUsd !== null ? (
        <span className="code-studio-card-body">
          {t(
            "This picture is already paid for ({price}, counted in the run). Writing it sends nothing and charges nothing more.",
            { price: formatUsd(card.keptUsd) },
          )}
        </span>
      ) : null}
      {card.source ? (
        <span className="code-studio-card-body">
          {t("It starts from {path}, which is sent to the Studio.", { path: card.source })}
        </span>
      ) : null}
      {card.replaces.length ? (
        <span className="code-studio-card-body code-studio-card-replaces">
          {card.replaces.length === 1
            ? t("It replaces the existing file {files}.", { files: card.replaces.join(", ") })
            : t("It replaces {count} existing files: {files}.", {
                count: card.replaces.length,
                files: card.replaces.join(", "),
              })}
        </span>
      ) : null}
      {card.watermarked ? (
        <span className="code-studio-card-body code-studio-card-watermark">
          {card.watermarkMeasured
            ? t(
                "This model's pictures carry the operator's watermark. For an icon your app ships, decline and ask for a premium model.",
              )
            : t(
                "The operator's catalog lists this model as standard, so its pictures may carry the operator's watermark (deduced from the catalog, not measured). For an icon your app ships, decline and ask for a premium model.",
              )}
        </span>
      ) : null}
      <span className="code-studio-card-label">{t("Description written by the assistant")}</span>
      <blockquote className="code-studio-card-prompt">{card.prompt}</blockquote>
      <span className="code-studio-card-label">
        {t(
          "Only key shapes and NAME=value settings are recognised: a password or token written in a sentence, in any language (such as 'mot de passe : ...'), is not. Read the description before you generate.",
        )}
      </span>
      {card.sandboxed ? null : (
        <span className="code-studio-card-body code-studio-card-unsandboxed">
          <IconShieldBreak size={14} aria-hidden />
          {t("Without sandbox: the agent can write anywhere you can.")}
        </span>
      )}
      <span className="code-studio-card-actions">
        <button
          type="button"
          className="code-mode-toggle code-studio-generate"
          disabled={busy !== null}
          onClick={() => answer(true)}
        >
          {busy === "generate"
            ? t("Generating")
            : card.keptUsd !== null
              ? t("Write the files")
              : t("Generate for {price}", { price })}
        </button>
        <button
          type="button"
          className="code-mode-toggle"
          disabled={busy !== null}
          onClick={() => answer(false)}
        >
          {t("Decline")}
        </button>
      </span>
      {error ? (
        <span className="code-studio-card-error" role="alert">
          {error}
        </span>
      ) : null}
    </section>
  );
}

function titleOf(card: StudioCard): string {
  if (card.asset === "ios_app_icon") return t("The run asks the Studio for an iOS app icon set");
  return t("The run asks the Studio for an image of {width} by {height} pixels", {
    width: card.width ?? 0,
    height: card.height ?? 0,
  });
}
