import { useState } from "react";
import { messageFromError } from "../../../../lib/errors";
import { t } from "../../../../lib/i18n";
import {
  formatUsd,
  outcomeLabel,
  parseTeamDigest,
  phaseLabel,
  TEAM_MAX_REPRISES,
  type TeamPhase,
} from "../../../../lib/code/team-digest";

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

/** The pilot's question a gesture answers: the card's number and the
 * question's number, as the digest says them. */
export type TeamAsk = { n: number; q: number };

/**
 * A team's queue on the phone (lot C7.6): the same queue, read only, with
 * one gesture: answering the pilot's open question (pass 2, ADR-0132
 * addendum). The phone has no orchestrator; the answer is a signed gesture
 * of the pattern of C6.3 (`onAnswer`, which the screen binds to the run),
 * judged by the computer against its own loop, and the phone says what
 * became of it (`answerState`, the desk's word in a sentence). Without
 * `onAnswer` the question is read here and answered on the computer. The
 * digest comes from the run mirror's `team` column and is read whole or not
 * at all: a digest this build does not read (a later version, a key it does
 * not know) is said, never shown in part. The pilot's text is text.
 */
export function TeamPhone({
  team,
  onAnswer,
  answerState,
}: {
  team: unknown;
  onAnswer?: (ask: TeamAsk, text: string) => Promise<unknown>;
  answerState?: string | null;
}) {
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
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
          <pre className="team-text" data-untrusted="true">
            {digest.ask.text}
          </pre>
          {onAnswer && digest.waiting === "answer" ? (
            <form
              className="team-answer"
              onSubmit={async (event) => {
                event.preventDefault();
                const ask = digest.ask;
                const text = draft.trim();
                if (!ask || !text || busy) return;
                setBusy(true);
                setError(null);
                try {
                  await onAnswer({ n: ask.n, q: ask.q }, text);
                  setDraft("");
                } catch (failure) {
                  setError(messageFromError(failure));
                } finally {
                  setBusy(false);
                }
              }}
            >
              <label className="team-answer-label" htmlFor="team-answer-text">
                {t("Your answer to the pilot")}
              </label>
              <textarea
                id="team-answer-text"
                className="team-answer-text"
                rows={3}
                value={draft}
                maxLength={1000}
                onChange={(event) => setDraft(event.target.value)}
              />
              <button type="submit" className="team-answer-send" disabled={busy || !draft.trim()}>
                {t("Send answer")}
              </button>
              {error ? (
                <p className="team-note" role="alert">
                  {error}
                </p>
              ) : null}
            </form>
          ) : (
            <p className="team-note">{t("Answer on your computer.")}</p>
          )}
          {answerState ? (
            <p className="team-note" role="status">
              {answerState}
            </p>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}
