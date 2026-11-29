import { IconCheckmark1Small } from "central-icons/IconCheckmark1Small";
import { IconCrossMedium } from "central-icons/IconCrossMedium";
import { IconPencil } from "central-icons/IconPencil";
import { useEffect, useState } from "react";
import {
  answerLearnedRule,
  type LearnedAnswer,
  type LearnedProposal,
  type LearnedRule,
  learnedApartText,
  learnedFile,
  learnedHeldText,
  learnedJailText,
  learnedOriginText,
  learnedReadersText,
  learnedResemblesText,
  learnedRuleText,
  learnedRunGone,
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
 * or refuses from then on. A refused rule is not proposed again. The
 * button says that it writes AGENTS.md, and that the folder's trust is then
 * asked again (lot C8.5, second pass, B5). An instruction is the person's
 * own sentence; a reminder of what they reverted is never accepted as it
 * is, they write the rule (third pass, M1). The card says which engines
 * read the line in this folder (B1), and in which file: the one the agent's
 * runtime loads, never a new AGENTS.md beside it (fourth pass, M2). A line
 * of that file that only looks like the rule is shown, and the person says
 * whether theirs is another (B2). A paragraph Sub Rosa does not copy as it
 * is (a code line, a quotation, too long, or one that says nothing alone)
 * is shown with its reason, and the person writes the rule, the field
 * filled with it: no Accept writes it (fifth pass, M1).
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

  const startEdit = (proposal: LearnedProposal) => {
    if (proposal.rule.type === "instruction") setDraft(proposal.rule.sentence);
    else if (proposal.rule.type === "permission") setDraft(proposal.rule.pattern);
    else setDraft("");
    setEditing(proposal.id);
  };

  const saveEdit = (proposal: LearnedProposal) => {
    const text = draft.trim();
    if (text === "") return;
    // A rule written for a reminder is the person's own sentence.
    const rule: LearnedRule =
      proposal.rule.type === "permission"
        ? { ...proposal.rule, pattern: text }
        : { type: "instruction", sentence: text };
    answer(proposal, { answer: "edit", rule });
  };

  const writes = (proposal: LearnedProposal) => proposal.rule.type !== "permission";
  const acceptLabel = (proposal: LearnedProposal) =>
    writes(proposal) ? t("Accept and write {file}", { file: learnedFile(proposal) }) : t("Accept");

  return (
    <section className="code-learned" aria-label={t("Rules learned from your review")}>
      <p className="code-learned-title">{t("Rules learned from your review")}</p>
      <p className="code-review-note">
        {t(
          "Sub Rosa proposes these from what you reverted and commented. None applies until you accept it. An accepted instruction goes into the project's context file, where you review it like any change.",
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
                    writes(proposal)
                      ? t("The rule, in one sentence of yours")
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
                    disabled={busy !== null || draft.trim() === ""}
                    onClick={() => saveEdit(proposal)}
                  >
                    <IconCheckmark1Small size={14} aria-hidden />
                    {writes(proposal) ? acceptLabel(proposal) : t("Accept as written")}
                  </button>
                  <button type="button" className="btn btn-ghost" onClick={() => setEditing(null)}>
                    {t("Cancel")}
                  </button>
                </div>
              </div>
            ) : (
              <>
                <p className="code-learned-rule">
                  {learnedRuleText(proposal.rule, proposal.from.length)}
                </p>
                <p className="code-learned-origin">{learnedOriginText(proposal)}</p>
                {learnedRunGone(proposal) ? (
                  <p className="code-learned-origin">
                    {t(
                      "The chat this rule comes from was deleted. The rule stays as you answer it.",
                    )}
                  </p>
                ) : null}
                {learnedHeldText(proposal) ? (
                  <p className="code-review-note" data-held="true">
                    {learnedHeldText(proposal)}
                  </p>
                ) : proposal.rule.type === "instruction" ? (
                  <p className="code-review-note">
                    {t(
                      "Accepting copies your paragraph into {file} as you wrote it. Sub Rosa then asks again whether you trust this folder, as for any change to that file.",
                      { file: learnedFile(proposal) },
                    )}
                  </p>
                ) : null}
                {learnedApartText(proposal) ? (
                  <p className="code-review-note" data-apart="true">
                    {learnedApartText(proposal)}
                  </p>
                ) : null}
                {learnedJailText(proposal) ? (
                  <p className="code-review-note" data-jail="true">
                    {learnedJailText(proposal)}
                  </p>
                ) : null}
                {proposal.rule.type === "instruction" && learnedReadersText(proposal) ? (
                  <p className="code-review-note" data-readers="true">
                    {learnedReadersText(proposal)}
                  </p>
                ) : null}
                {learnedResemblesText(proposal) ? (
                  <p className="code-review-note" data-resembles="true">
                    {learnedResemblesText(proposal)}
                  </p>
                ) : null}
                <div className="code-learned-actions">
                  {proposal.rule.type === "reminder" || proposal.held ? null : (
                    <button
                      type="button"
                      className="btn btn-secondary"
                      disabled={busy !== null}
                      onClick={() =>
                        answer(proposal, {
                          answer: learnedResemblesText(proposal) ? "accept_beside" : "accept",
                        })
                      }
                    >
                      <IconCheckmark1Small size={14} aria-hidden />
                      {learnedResemblesText(proposal) ? t("Write mine too") : acceptLabel(proposal)}
                    </button>
                  )}
                  <button
                    type="button"
                    className={
                      proposal.rule.type === "reminder" || proposal.held
                        ? "btn btn-secondary"
                        : "btn btn-ghost"
                    }
                    disabled={busy !== null}
                    onClick={() => startEdit(proposal)}
                  >
                    <IconPencil size={14} aria-hidden />
                    {proposal.rule.type === "reminder" || proposal.held
                      ? t("Write the rule")
                      : t("Edit")}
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
            <p className="code-learned-rule">
              {learnedRuleText(proposal.rule, proposal.from.length)}
            </p>
            <p className="code-learned-origin">
              {proposal.written
                ? (learnedReadersText(proposal) ??
                  (proposal.already_there
                    ? t("Already in {file}: nothing was written.", { file: proposal.written })
                    : t(
                        "Accepted, written in {file}. Sub Rosa asks again whether you trust this folder.",
                        { file: proposal.written },
                      )))
                : t("Accepted, in force for this project.")}
            </p>
            {learnedRunGone(proposal) ? (
              <p className="code-learned-origin">
                {t("The chat this rule comes from was deleted. The rule stays in force.")}
              </p>
            ) : null}
            {proposal.rule.type === "permission" ? (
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
