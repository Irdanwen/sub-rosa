import { IconCheckmark1Small } from "central-icons/IconCheckmark1Small";
import { IconCrossMedium } from "central-icons/IconCrossMedium";
import { IconPencil } from "central-icons/IconPencil";
import { useEffect, useState } from "react";
import {
  answerLearnedRule,
  INSTRUCTION_KINDS,
  type InstructionKind,
  instructionKindLabel,
  type LearnedAnswer,
  type LearnedProposal,
  type LearnedRule,
  learnedOriginText,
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
 * asked again (lot C8.5, second pass, B5).
 */
export function LearnedRules({ sessionId }: { sessionId: string }) {
  const [proposals, setProposals] = useState<LearnedProposal[]>([]);
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [draftKind, setDraftKind] = useState<InstructionKind>("never");
  const [draftOver, setDraftOver] = useState("");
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
    if (proposal.rule.type === "instruction") {
      setDraft(proposal.rule.object);
      setDraftKind(proposal.rule.kind);
      setDraftOver(proposal.rule.over ?? "");
    } else {
      setDraft(proposal.rule.pattern);
    }
    setEditing(proposal.id);
  };

  const draftReady = (proposal: LearnedProposal) =>
    draft.trim() !== "" &&
    (proposal.rule.type !== "instruction" || draftKind !== "prefer" || draftOver.trim() !== "");

  const saveEdit = (proposal: LearnedProposal) => {
    if (!draftReady(proposal)) return;
    const object = draft.trim();
    const rule: LearnedRule =
      proposal.rule.type === "instruction"
        ? {
            type: "instruction",
            kind: draftKind,
            object,
            ...(draftKind === "prefer" ? { over: draftOver.trim() } : {}),
          }
        : { ...proposal.rule, pattern: object };
    answer(proposal, { answer: "edit", rule });
  };

  const acceptLabel = (proposal: LearnedProposal) =>
    proposal.rule.type === "instruction" ? t("Accept and write AGENTS.md") : t("Accept");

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
                {proposal.rule.type === "instruction" ? (
                  <select
                    className="code-learned-input"
                    aria-label={t("What the agent does")}
                    value={draftKind}
                    onChange={(event) => setDraftKind(event.target.value as InstructionKind)}
                  >
                    {INSTRUCTION_KINDS.map((kind) => (
                      <option key={kind} value={kind}>
                        {instructionKindLabel(kind)}
                      </option>
                    ))}
                  </select>
                ) : null}
                <textarea
                  className="code-learned-input"
                  aria-label={
                    proposal.rule.type === "instruction"
                      ? t("What it applies to, in your words")
                      : t("The command or file pattern, as you want it")
                  }
                  value={draft}
                  rows={2}
                  onChange={(event) => setDraft(event.target.value)}
                />
                {proposal.rule.type === "instruction" && draftKind === "prefer" ? (
                  <textarea
                    className="code-learned-input"
                    aria-label={t("What it is preferred to")}
                    value={draftOver}
                    rows={1}
                    onChange={(event) => setDraftOver(event.target.value)}
                  />
                ) : null}
                <div className="code-learned-actions">
                  <button
                    type="button"
                    className="btn btn-secondary"
                    disabled={busy !== null || !draftReady(proposal)}
                    onClick={() => saveEdit(proposal)}
                  >
                    <IconCheckmark1Small size={14} aria-hidden />
                    {proposal.rule.type === "instruction"
                      ? t("Accept and write AGENTS.md")
                      : t("Accept as written")}
                  </button>
                  <button type="button" className="btn btn-ghost" onClick={() => setEditing(null)}>
                    {t("Cancel")}
                  </button>
                </div>
              </div>
            ) : (
              <>
                <p className="code-learned-rule">{learnedRuleText(proposal.rule)}</p>
                <p className="code-learned-origin">{learnedOriginText(proposal)}</p>
                {learnedRunGone(proposal) ? (
                  <p className="code-learned-origin">
                    {t(
                      "The chat this rule comes from was deleted. The rule stays as you answer it.",
                    )}
                  </p>
                ) : null}
                {proposal.rule.type === "instruction" ? (
                  <p className="code-review-note">
                    {t(
                      "Accepting writes this line into AGENTS.md. Sub Rosa then asks again whether you trust this folder, as for any change to that file.",
                    )}
                  </p>
                ) : null}
                <div className="code-learned-actions">
                  <button
                    type="button"
                    className="btn btn-secondary"
                    disabled={busy !== null}
                    onClick={() => answer(proposal, { answer: "accept" })}
                  >
                    <IconCheckmark1Small size={14} aria-hidden />
                    {acceptLabel(proposal)}
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost"
                    disabled={busy !== null}
                    onClick={() => startEdit(proposal)}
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
                ? t(
                    "Accepted, written in {file}. Sub Rosa asks again whether you trust this folder.",
                    { file: proposal.written },
                  )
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
