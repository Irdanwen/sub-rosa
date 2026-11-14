import { IconArrowRotateClockwise } from "central-icons/IconArrowRotateClockwise";
import { IconCheckmark1Small } from "central-icons/IconCheckmark1Small";
import { useCallback, useEffect, useState } from "react";
import { currentChatSeams } from "../../../lib/code/chat-seams";
import {
  codePlanApprove,
  codePlanRead,
  noteRunMode,
  planApprovedMessage,
  useRunMode,
} from "../../../lib/code/modes";
import { errorCode } from "../../../lib/code/timeline";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";

type Shown = { text: string; print: string };

/**
 * The run's plan in the dock (lot C2.5): `.subrosa/plan.md`, as the
 * assistant wrote it in Plan mode, and "Approve and switch to Build".
 * What is approved is the plan shown, by its print (audit P2, M-4): Rust
 * refuses when the file changed since, and the new plan is shown instead;
 * the assistant is sent the approved text itself, not the file's name.
 */
export function PlanPanel({ sessionId }: { sessionId: string }) {
  const { mode } = useRunMode(sessionId, true);
  const [plan, setPlan] = useState<Shown | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async (): Promise<void> => {
    setError(null);
    try {
      const read = await codePlanRead(sessionId);
      setPlan(read.text != null && read.print ? { text: read.text, print: read.print } : null);
    } catch (cause) {
      setPlan(null);
      setError(messageFromError(cause));
    }
  }, [sessionId]);
  useEffect(() => {
    void load();
  }, [load]);

  const approve = async () => {
    if (!plan || busy) return;
    setError(null);
    setNote(null);
    setBusy(true);
    try {
      const approved = await codePlanApprove(sessionId, plan.print);
      noteRunMode(sessionId, approved.mode);
      const seams = currentChatSeams();
      if (seams && !seams.isBusy(sessionId)) {
        await seams.send(sessionId, planApprovedMessage(approved.text));
        setNote(
          t("The plan is approved: the run is in Build mode and the assistant carries it out."),
        );
      } else {
        setNote(
          t("The plan is approved and the run is in Build mode. Ask the assistant to start."),
        );
      }
    } catch (cause) {
      if (errorCode(cause) === "code_plan_changed") {
        await load();
        setNote(
          t("The plan changed since you read it. This is the new one: read it, then approve it."),
        );
      } else {
        setError(messageFromError(cause));
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="code-plan">
      <p className="code-plan-mode">
        {mode.mode === "plan"
          ? t("Plan mode: the assistant reads only, and writes its plan here.")
          : t("Build mode: the assistant works under your code rules.")}
      </p>
      {plan ? (
        <pre className="code-plan-text">{plan.text}</pre>
      ) : (
        <p className="code-tool-note">
          {t("No plan yet. In Plan mode, the assistant writes it here.")}
        </p>
      )}
      {error ? (
        <p className="code-tool-note" data-tone="danger" role="alert">
          {error}
        </p>
      ) : null}
      {note ? (
        <p className="code-tool-note" role="status">
          {note}
        </p>
      ) : null}
      <div className="code-plan-actions">
        <button type="button" className="btn btn-ghost" onClick={() => void load()}>
          <IconArrowRotateClockwise size={14} aria-hidden />
          {t("Refresh")}
        </button>
        <button
          type="button"
          className="btn btn-secondary"
          disabled={!plan || busy || mode.mode !== "plan"}
          onClick={() => void approve()}
        >
          <IconCheckmark1Small size={14} aria-hidden />
          {t("Approve and switch to Build")}
        </button>
      </div>
    </div>
  );
}
