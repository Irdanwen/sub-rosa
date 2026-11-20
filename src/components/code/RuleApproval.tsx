import "../../styles/code-rules.css";
import { IconShieldBreak } from "central-icons/IconShieldBreak";
import { useId, useState } from "react";
import type { AgentChatApprovalPart } from "../../lib/agent-chat-runtime";
import { t } from "../../lib/i18n";
import { ruleApprovalFor, setRuleEdit, unlockCheck } from "../../lib/code/rule-approval";
import { TrustFromApproval } from "./ProjectTrust";

// The card's "always" note lives with the check approvals; the approval card
// imports both from here so it reads one module for its code-rule parts.
export { approvalAlwaysNote } from "../../lib/code/check-approval";

/**
 * An approval card's description, and for a code rule's (lot C3.1,
 * ADR-0126) what "always" would keep: one rule per command that asked, each
 * editable before the person confirms, and "Without sandbox" when the agent
 * runs outside the write jail. The surface of lot C2.x (the run bar, the
 * rules in Settings) will list and remove kept rules; until then a kept
 * rule lives in the person's settings file and is shown only here.
 */
export function ApprovalDescription({ part }: { part: AgentChatApprovalPart }) {
  const rule = ruleApprovalFor(part.sessionId, part.id);
  const pending = part.status === "pending" && part.choice === undefined;
  return (
    <>
      <p>{part.description}</p>
      {rule && !rule.sandboxed ? (
        <p className="code-rule-unsandboxed">
          <IconShieldBreak size={14} aria-hidden />
          {t("Without sandbox: the agent can write anywhere you can.")}
        </p>
      ) : null}
      {rule && pending && part.allowPermanent && rule.keepable ? (
        <RuleEditor part={part} proposals={rule.proposals} />
      ) : null}
      {rule?.offerTrust && pending ? <TrustFromApproval /> : null}
      {rule?.unlock && pending ? <UnlockCheck part={part} file={rule.unlock.file} /> : null}
    </>
  );
}

/** Lifts the sandbox's lock of one check for the run (lot C8.1, ADR-0141):
 * the person's gesture, never the judge's. */
function UnlockCheck({ part, file }: { part: AgentChatApprovalPart; file: string }) {
  const [state, setState] = useState<"idle" | "failed">("idle");
  // The file Rust says it unlocked, never the one the card was handed.
  const [confirmed, setConfirmed] = useState<string | null>(null);
  if (confirmed !== null) {
    return (
      <p className="code-rule-hint" role="status">
        {t("Unlocked for this run: the agent's next edits of {file} go on without asking.", {
          file: confirmed,
        })}
      </p>
    );
  }
  return (
    <p className="code-rule-hint">
      <button
        type="button"
        className="code-rule-unlock"
        onClick={() => {
          unlockCheck(part.sessionId, part.id).then(
            (file) => (file === null ? setState("failed") : setConfirmed(file)),
            () => setState("failed"),
          );
        }}
      >
        {t("Unlock {file} for this run", { file })}
      </button>
      {state === "failed" ? (
        <span role="alert">
          {" "}
          {t(
            "This card can no longer unlock its file. Answer it, and Sub Rosa asks again next time.",
          )}
        </span>
      ) : null}
    </p>
  );
}

function RuleEditor({
  part,
  proposals,
}: {
  part: AgentChatApprovalPart;
  proposals: { tool: string; pattern: string; subject: string }[];
}) {
  const [patterns, setPatterns] = useState(() => proposals.map((proposal) => proposal.pattern));
  const labelId = useId();
  return (
    <fieldset className="code-rule-editor" aria-labelledby={labelId}>
      <legend id={labelId}>{t("Allow always keeps these rules in your settings:")}</legend>
      {proposals.map((proposal, index) => (
        <label key={`${proposal.tool}:${proposal.subject}`} className="code-rule-row">
          <span className="code-rule-tool">
            {proposal.tool === "external_directory"
              ? t("Folder outside the project")
              : proposal.tool === "terminal"
                ? t("Command")
                : t("Tool {name}", { name: proposal.tool })}
          </span>
          <input
            className="code-rule-input"
            type="text"
            spellCheck={false}
            value={patterns[index] ?? ""}
            aria-label={t("Rule for {request}", { request: proposal.subject })}
            onChange={(event) => {
              const value = event.target.value;
              setPatterns((current) => current.map((item, at) => (at === index ? value : item)));
              setRuleEdit(part.sessionId, part.id, index, value);
            }}
          />
        </label>
      ))}
      <p className="code-rule-hint">
        {t("A * stands for any text. The rule must still cover this request.")}
      </p>
    </fieldset>
  );
}
