import { IconCheckmark1Small } from "central-icons/IconCheckmark1Small";
import { IconCrossMedium } from "central-icons/IconCrossMedium";
import { IconPencil } from "central-icons/IconPencil";
import { useEffect, useState } from "react";
import {
  answerLearnedRule,
  type LearnedAnswer,
  type LearnedProposal,
  learnedOriginText,
  learnedRuleText,
  listLearnedRules,
  onLearnedRules,
} from "../../../lib/code/learned-rules";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";

/**
 * Rules learned from this review (lot C8.5, ADR-0145): each proposed rule
 * with where it comes from, and the person's three answers. Nothing is in
 * force before "Accept": an instruction then goes into the project's
 * AGENTS.md, where it shows as a change, and a permission rule asks first
 * or refuses from then on. A refused rule is not proposed again.
 */
export function LearnedRules({ sessionId }: { sessionId: string }) {
  const [proposals, setProposals] = useState<LearnedProposal[]>([]);
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const stop = onLearnedRules(setProposals);
    // No Code mode run yet: nothing to list, and nothing to say.
    void listLearnedRules(sessionId).catch(() => setProposals([]));
    return stop;
  }, [sessionId]);

  const pending = proposals.filter((proposal) => proposal.state === "pending");
  const kept = proposals.filter((proposal) => proposal.state === "accepted");
  if (pending.length === 0 && kept.length === 0) return null;

  const answer = (proposal: LearnedProposal, given: LearnedAnswer) => {
    if (busy) return;
    setBusy(proposal.id);
    setError(null);
    void answerLearnedRule(sessionId, proposal.id, given)
      .then(() => setEditing(null))
      .catch((cause) => setError(messageFromError(cause)))
      .finally(() => setBusy(null));
  };

  const saveEdit = (proposal: LearnedProposal) => {
    const text = draft.trim();
    if (!text) return;
    const rule =
      proposal.rule.kind === "instruction"
        ? { kind: "instruction" as const, text }
        : { ...proposal.rule, pattern: text };
    answer(proposal, { answer: "edit", rule });
  };

  return (
    <section className="code-learned" aria-label={t("Rules learned from your review")}>
      <p className="code-learned-title">{t("Rules learned from your review")}</p>
      <p className="code-review-note">
        {t(
          "Sub Rosa proposes these from what you reverted and commented. None applies until you accept it. An accepted instruction goes into AGENTS.md, where you review it like any change.",
        )}
      </p>
      {error ? (
        <p className="code-review-error" role="alert">
          {error}
        </p>
      ) : null}
      <ul className="code-learned-list">
        {pending.map((proposal) => (
          <li key={proposal.id} className="code-learned-item">
            {editing === proposal.id ? (
              <div className="code-learned-edit">
                <textarea
                  className="code-learned-input"
                  aria-label={
                    proposal.rule.kind === "instruction"
                      ? t("The rule, as you want it")
                      : t("The command or file pattern, as you want it")
                  }
                  value={draft}
                  rows={2}
                  onChange={(event) => setDraft(event.target.value)}
                />
                <div className="code-learned-actions">
                  <button
                    type="button"
                    className="btn btn-secondary"
                    disabled={busy !== null || !draft.trim()}
                    onClick={() => saveEdit(proposal)}
                  >
                    <IconCheckmark1Small size={14} aria-hidden />
                    {t("Accept as written")}
                  </button>
                  <button type="button" className="btn btn-ghost" onClick={() => setEditing(null)}>
                    {t("Cancel")}
                  </button>
                </div>
              </div>
            ) : (
              <>
                <p className="code-learned-rule">{learnedRuleText(proposal.rule)}</p>
                <p className="code-learned-origin">{learnedOriginText(proposal.from)}</p>
                <div className="code-learned-actions">
                  <button
                    type="button"
                    className="btn btn-secondary"
                    disabled={busy !== null}
                    onClick={() => answer(proposal, { answer: "accept" })}
                  >
                    <IconCheckmark1Small size={14} aria-hidden />
                    {t("Accept")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost"
                    disabled={busy !== null}
                    onClick={() => {
                      setDraft(
                        proposal.rule.kind === "instruction"
                          ? proposal.rule.text
                          : proposal.rule.pattern,
                      );
                      setEditing(proposal.id);
                    }}
                  >
                    <IconPencil size={14} aria-hidden />
                    {t("Edit")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost"
                    disabled={busy !== null}
                    onClick={() => answer(proposal, { answer: "refuse" })}
                  >
                    <IconCrossMedium size={14} aria-hidden />
                    {t("Refuse")}
                  </button>
                </div>
              </>
            )}
          </li>
        ))}
        {kept.map((proposal) => (
          <li key={proposal.id} className="code-learned-item" data-kept="true">
            <p className="code-learned-rule">{learnedRuleText(proposal.rule)}</p>
            <p className="code-learned-origin">
              {proposal.written
                ? t("Accepted, written in {file}.", { file: proposal.written })
                : t("Accepted, in force for this project.")}
            </p>
            {proposal.rule.kind === "permission" ? (
              <div className="code-learned-actions">
                <button
                  type="button"
                  className="btn btn-ghost"
                  disabled={busy !== null}
                  onClick={() => answer(proposal, { answer: "withdraw" })}
                >
                  {t("Stop using this rule")}
                </button>
              </div>
            ) : null}
          </li>
        ))}
      </ul>
    </section>
  );
}
