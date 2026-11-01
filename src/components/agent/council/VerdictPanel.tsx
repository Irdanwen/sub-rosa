import { t } from "../../../lib/i18n";
import { listen } from "@tauri-apps/api/event";
import {
  fetchRepositoryNotice,
  type RepositoryNotice,
  repositoryNoticeText,
} from "../../../lib/code-mode";
import { messageFromError } from "../../../lib/errors";
import { IconCircleCheck } from "central-icons/IconCircleCheck";
import { IconCircleQuestionmark } from "central-icons/IconCircleQuestionmark";
import { IconCircleX } from "central-icons/IconCircleX";
import { IconCrossSmall } from "central-icons/IconCrossSmall";
import { useCallback, useEffect, useState } from "react";
import {
  councilCycle as fetchCycle,
  councilRequestVerdict,
  councilRetake,
  councilVerdicts as fetchVerdicts,
  COUNCIL_EVENT,
  needsRetake,
  retakesLeft,
  verdictTally,
  type CouncilCycle,
  type CouncilVerdict,
  type CriterionStatus,
} from "../../../lib/council";

/**
 * The verdict: finished work read against the mandate that asked for it.
 *
 * It is offered rather than run. Accepting a mandate bought a deliberation, not
 * a reading of whatever came out hours later, and the moment the work lands is
 * exactly when the user knows whether they want one.
 *
 * A verdict never announces a score. It answers each criterion with the
 * evidence that settled it, names what no criterion covered, and stops.
 */
export function VerdictPanel({
  mandateId,
  readReply,
  onRetake,
  onClose,
}: {
  mandateId: string;
  /** What the agent said when it reported finished, for a sitting that left
   * nothing on disk. Injected rather than read here, like SessionUsagePanel's
   * fetcher: the transcript lives behind the gateway and this panel has no
   * business knowing that. Returning nothing is fine -- Rust prefers the
   * working folder anyway and refuses when neither exists. */
  readReply: (sessionId: string) => Promise<string | undefined>;
  /** Sends the corrective instructions as a follow-up turn in the session that
   * did the work. The id is passed explicitly: by the time a verdict is read
   * the user may well be looking at a different session, and a correction
   * delivered to the wrong one is a correction delivered to nobody. */
  onRetake: (prompt: string, sessionId: string | null) => Promise<void>;
  /** The round is handed back so the caller can remember a declined offer and
   * not re-open it at the agent's next pause. */
  onClose: (round?: number) => void;
}) {
  const [cycle, setCycle] = useState<CouncilCycle | null>(null);
  const [verdicts, setVerdicts] = useState<CouncilVerdict[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<RepositoryNotice | null>(null);
  const workingDir = cycle?.workingDir ?? null;
  const baseCommit = cycle?.baseCommit ?? null;

  // A repository the app refused (it points outside the folder) leaves the
  // council reading the files' times instead of a diff: said in one line.
  useEffect(() => {
    if (!workingDir) {
      setNotice(null);
      return;
    }
    let live = true;
    void fetchRepositoryNotice(workingDir, baseCommit).then((value) => {
      if (live) setNotice(value);
    });
    return () => {
      live = false;
    };
  }, [workingDir, baseCommit]);

  useEffect(() => {
    let live = true;
    const read = () => {
      void fetchCycle(mandateId).then((row) => {
        if (live && row) setCycle(row);
      });
      void fetchVerdicts(mandateId).then((rows) => {
        if (live) setVerdicts(rows);
      });
    };
    read();
    const unlisten = listen<CouncilCycle>(COUNCIL_EVENT, (event) => {
      if (event.payload.id !== mandateId) return;
      read();
    });
    return () => {
      live = false;
      void unlisten.then((off) => off());
    };
  }, [mandateId]);

  const ask = useCallback(async () => {
    setBusy(true);
    setError(null);
    try {
      // The work may have left nothing on disk -- an analysis, a rating, a
      // rewritten text lives in the reply and nowhere else. Rust prefers a
      // diff when there is a folder and falls back to this, so handing it over
      // costs nothing when the folder is the real evidence.
      const sessionId = cycle?.sessionId ?? undefined;
      const reply = sessionId ? await readReply(sessionId).catch(() => undefined) : undefined;
      await councilRequestVerdict(mandateId, reply);
    } catch (err) {
      setError(messageFromError(err));
    } finally {
      setBusy(false);
    }
  }, [cycle?.sessionId, mandateId, readReply]);

  const correct = useCallback(async () => {
    setBusy(true);
    setError(null);
    try {
      const retake = await councilRetake(mandateId);
      await onRetake(retake.prompt, retake.cycle.sessionId ?? null);
      // No round is passed: a correction is not a declined offer, and the next
      // verdict belongs to the round that just opened.
      onClose();
    } catch (err) {
      setError(messageFromError(err));
    } finally {
      setBusy(false);
    }
  }, [mandateId, onClose, onRetake]);

  const latest = verdicts.at(-1);
  const running = latest?.status === "running" || cycle?.status === "reviewing";
  const left = cycle ? retakesLeft(cycle) : 0;

  return (
    <section className="council-verdict" aria-label={t("Verdict")}>
      <header className="council-header">
        <div className="council-header-text">
          <h2 className="council-title">{t("The verdict")}</h2>
          {cycle ? <p className="council-request">{cycle.request}</p> : null}
        </div>
        <button
          type="button"
          className="icon-button"
          onClick={() => onClose(cycle?.round)}
          aria-label={t("Close")}
        >
          <IconCrossSmall size={16} aria-hidden />
        </button>
      </header>

      {repositoryNoticeText(notice) ? (
        <p className="council-status">{repositoryNoticeText(notice)}</p>
      ) : null}

      {!latest && !running ? (
        <>
          <p className="council-status">
            {t(
              "The agent has stopped. The council can read what changed against the mandate it issued, on models the work was not written on.",
            )}
          </p>
          <div className="council-actions">
            <button
              type="button"
              className="primary-action"
              disabled={busy}
              onClick={() => void ask()}
            >
              {t("Have it read")}
            </button>
            <button
              type="button"
              className="council-secondary"
              onClick={() => onClose(cycle?.round)}
            >
              {t("Not now")}
            </button>
          </div>
        </>
      ) : null}

      {running ? (
        <p className="council-status" role="status">
          {t("Reading what changed…")}
        </p>
      ) : null}

      {latest?.status === "failed" ? (
        <div className="council-notice council-failed" role="alert">
          <h3 className="council-notice-title">{t("The reading stopped")}</h3>
          <p>{latest.lastError ?? t("Something went wrong.")}</p>
          <div className="council-actions">
            <button
              type="button"
              className="council-secondary"
              disabled={busy}
              onClick={() => void ask()}
            >
              {t("Try again")}
            </button>
          </div>
        </div>
      ) : null}

      {verdicts
        .filter((verdict) => verdict.status === "ready")
        .map((verdict) => (
          <VerdictRound key={verdict.round} verdict={verdict} />
        ))}

      {latest?.status === "ready" ? (
        <div className="council-actions">
          {needsRetake(latest) && left > 0 ? (
            <button
              type="button"
              className="primary-action"
              disabled={busy}
              onClick={() => void correct()}
            >
              {t("Send it back ({left} left)", { left })}
            </button>
          ) : null}
          {needsRetake(latest) && left === 0 ? (
            <p className="council-status">
              {t(
                "Both corrections have been used. What is still unsatisfied is listed above, and the next move is yours.",
              )}
            </p>
          ) : null}
          {!needsRetake(latest) ? (
            <p className="council-status">{t("Everything the mandate asked for holds.")}</p>
          ) : null}
          <button type="button" className="council-secondary" onClick={() => onClose(cycle?.round)}>
            {t("Close")}
          </button>
        </div>
      ) : null}

      {error ? (
        <p className="council-problems" role="alert">
          {error}
        </p>
      ) : null}
    </section>
  );
}

function VerdictRound({ verdict }: { verdict: CouncilVerdict }) {
  const tally = verdictTally(verdict);
  return (
    <article className="council-verdict-round">
      <h3 className="council-notice-title">
        {verdict.round === 0
          ? t("First reading")
          : t("After correction {round}", { round: verdict.round })}
        <span className="council-verdict-tally">
          {t("{satisfied} of {total} criteria hold", {
            satisfied: tally.satisfied,
            total: tally.total,
          })}
          {tally.unverifiable > 0
            ? `, ${t("{count} could not be checked", { count: tally.unverifiable })}`
            : ""}
        </span>
      </h3>

      {verdict.summary ? <p className="council-verdict-summary">{verdict.summary}</p> : null}

      <ol className="council-criteria-list">
        {verdict.criteria.map((criterion) => (
          <li key={criterion.statement} data-status={criterion.status}>
            <StatusIcon status={criterion.status} />
            <span className="council-criterion-text">
              <span>{criterion.statement}</span>
              {criterion.evidence ? (
                <span className="council-criterion-evidence">{criterion.evidence}</span>
              ) : null}
            </span>
          </li>
        ))}
      </ol>

      {verdict.findings.length > 0 ? (
        <div className="council-notice">
          <h4 className="council-notice-title">{t("Outside the criteria")}</h4>
          <ul>
            {verdict.findings.map((finding) => (
              <li key={`${finding.kind}-${finding.summary}`}>
                <span className="council-finding-kind">{findingLabel(finding.kind)}</span>
                {finding.summary}
                {finding.evidence ? (
                  <span className="council-criterion-evidence">{finding.evidence}</span>
                ) : null}
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </article>
  );
}

function findingLabel(kind: string): string {
  if (kind === "letter") return t("Satisfied in appearance only");
  if (kind === "skipped") return t("Asked for and not done");
  return t("Changed without being asked");
}

function StatusIcon({ status }: { status: CriterionStatus }) {
  if (status === "satisfied") return <IconCircleCheck size={16} aria-hidden />;
  if (status === "unsatisfied") return <IconCircleX size={16} aria-hidden />;
  return <IconCircleQuestionmark size={16} aria-hidden />;
}
