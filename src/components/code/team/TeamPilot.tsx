import { useState } from "react";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import {
  openQuestion,
  roleLabel,
  type TeamCard,
  type TeamView,
  teamAnswer,
  teamDecide,
  waitingFor,
} from "../../../lib/code/team";
import { UntrustedText } from "./UntrustedText";

function authorLabel(author: string): string {
  return author === "person" ? t("You") : roleLabel(author);
}

/**
 * The conversation with the pilot: the person's request word for word, the
 * log of the questions and answers of the task, and the one place the
 * person speaks. Only what the desktop waits for is offered: an answer to a
 * question of the pilot, or, once the coder has used both reprises, the
 * decision (new cards from the pilot, or stop). A gesture goes to the
 * desktop's checked path and the surface reads the rows again after it.
 */
export function TeamPilot({
  view,
  card,
  onChanged,
}: {
  view: TeamView;
  card: TeamCard;
  onChanged: () => void;
}) {
  const waiting = waitingFor(view);
  const mine = waiting?.taskId === card.id ? waiting : null;
  const question = mine?.kind === "answer" ? openQuestion(card) : null;
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const run = async (work: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
      setText("");
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setBusy(false);
      onChanged();
    }
  };

  return (
    <section className="team-pilot" aria-label={t("Conversation with the pilot")}>
      <h3 className="team-heading">{t("Pilot")}</h3>
      <div className="team-bubble" data-author="person">
        <span className="team-author">{t("Your request")}</span>
        <UntrustedText text={card.request} />
      </div>
      <div className="team-bubble" data-author="lead">
        <span className="team-author">{roleLabel("lead")}</span>
        <UntrustedText text={card.objective} />
      </div>
      {card.log.map((entry) => (
        <div key={entry.seq} className="team-bubble" data-author={entry.author}>
          <span className="team-author">{authorLabel(entry.author)}</span>
          <UntrustedText text={entry.text} />
        </div>
      ))}
      {question ? (
        <form
          className="team-form"
          onSubmit={(event) => {
            event.preventDefault();
            if (!text.trim()) return;
            void run(async () => {
              await teamAnswer(card.id, question.seq, text.trim());
              await teamDecide(view.mandateId, "resume");
            });
          }}
        >
          <label className="team-label" htmlFor={`team-answer-${card.id}`}>
            {t("Answer the pilot")}
          </label>
          <textarea
            id={`team-answer-${card.id}`}
            className="team-input"
            value={text}
            rows={3}
            onChange={(event) => setText(event.target.value)}
          />
          <button type="submit" className="btn btn-secondary" disabled={busy || !text.trim()}>
            {t("Send your answer")}
          </button>
        </form>
      ) : null}
      {mine?.kind === "decision" ? (
        <form
          className="team-form"
          onSubmit={(event) => {
            event.preventDefault();
            if (!text.trim()) return;
            void run(() => teamDecide(view.mandateId, "replan", card.id, text.trim()));
          }}
        >
          <p className="team-note">
            {t("The coder used both retries on this task. The pilot decides, with you.")}
          </p>
          <label className="team-label" htmlFor={`team-replan-${card.id}`}>
            {t("The pilot's new cards for this task")}
          </label>
          <textarea
            id={`team-replan-${card.id}`}
            className="team-input"
            value={text}
            rows={4}
            onChange={(event) => setText(event.target.value)}
          />
          <button type="submit" className="btn btn-secondary" disabled={busy || !text.trim()}>
            {t("Replace the task with these cards")}
          </button>
        </form>
      ) : null}
      {error ? (
        <p className="team-note" data-tone="danger" role="alert">
          {error}
        </p>
      ) : null}
    </section>
  );
}
