import { IconArrowRotateClockwise } from "central-icons/IconArrowRotateClockwise";
import { IconCheckmark1Small } from "central-icons/IconCheckmark1Small";
import { useCallback, useEffect, useState } from "react";
import { currentChatSeams } from "../../../lib/code/chat-seams";
import { PLAN_APPROVED_MESSAGE, useRunMode } from "../../../lib/code/modes";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import { hermesBridgeFileText } from "../../../lib/tauri";

/**
 * The run's plan in the dock (lot C2.5): `.subrosa/plan.md`, as the
 * assistant wrote it in Plan mode, and "Approve and switch to Build", which
 * switches the run and tells the assistant to carry the plan out.
 */
export function PlanPanel({ sessionId }: { sessionId: string }) {
  const { mode, set } = useRunMode(sessionId, true);
  const [plan, setPlan] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const path = mode.planPath ?? null;

  const load = useCallback(() => {
    if (!path) return;
    setError(null);
    void hermesBridgeFileText(path)
      .then((text) => setPlan(text))
      .catch(() => setPlan(null));
  }, [path]);
  useEffect(load, [load]);

  const approve = async () => {
    setError(null);
    try {
      await set("build");
      const seams = currentChatSeams();
      if (seams && !seams.isBusy(sessionId)) {
        await seams.send(sessionId, PLAN_APPROVED_MESSAGE);
        setNote(
          t("The plan is approved: the run is in Build mode and the assistant carries it out."),
        );
      } else {
        setNote(
          t("The plan is approved and the run is in Build mode. Ask the assistant to start."),
        );
      }
    } catch (cause) {
      setError(messageFromError(cause));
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
        <pre className="code-plan-text">{plan}</pre>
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
        <button type="button" className="btn btn-ghost" onClick={load}>
          <IconArrowRotateClockwise size={14} aria-hidden />
          {t("Refresh")}
        </button>
        <button
          type="button"
          className="btn btn-secondary"
          disabled={!plan || mode.mode !== "plan"}
          onClick={() => void approve()}
        >
          <IconCheckmark1Small size={14} aria-hidden />
          {t("Approve and switch to Build")}
        </button>
      </div>
    </div>
  );
}
