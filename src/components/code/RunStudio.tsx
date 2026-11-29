import "../../styles/code-studio.css";
import { IconImages1 } from "central-icons/IconImages1";
import { IconShieldBreak } from "central-icons/IconShieldBreak";
import { useState } from "react";
import { formatUsd } from "../../lib/code/guards";
import { answerCodeStudio, type StudioCard, useStudioCards } from "../../lib/code/studio";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";

/**
 * A run's Studio requests in the chat's session bar (lot C8.9, ADR-0148):
 * each card says what the run asks the Studio for, with which model, for
 * what price, and where the files go. Nothing is spent until the person
 * chooses Generate; the files then arrive as changes to review.
 */
export function RunStudio({ sessionId }: { sessionId: string }) {
  const { cards, refresh } = useStudioCards(sessionId);
  if (!cards.length) return null;
  return (
    <span className="code-studio">
      <span className="code-studio-cards">
        {cards.map((card) => (
          <StudioRequest key={card.id} card={card} onGone={refresh} />
        ))}
      </span>
    </span>
  );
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
      {card.source ? (
        <span className="code-studio-card-body">
          {t("It starts from {path}, which is sent to the Studio.", { path: card.source })}
        </span>
      ) : null}
      {card.watermarked ? (
        <span className="code-studio-card-body code-studio-card-watermark">
          {t(
            "This model's pictures carry the operator's watermark. For an icon your app ships, decline and ask for a premium model.",
          )}
        </span>
      ) : null}
      <span className="code-studio-card-label">{t("Description written by the assistant")}</span>
      <blockquote className="code-studio-card-prompt">{card.prompt}</blockquote>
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
          {busy === "generate" ? t("Generating") : t("Generate for {price}", { price })}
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
