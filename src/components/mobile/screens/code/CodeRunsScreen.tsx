import { t } from "../../../../lib/i18n";
import {
  type ApprovalKey,
  type ApprovalRequest,
  type RunMirror,
  formatUsd,
  listApprovalKeys,
  listApprovalRequests,
  listRunMirrors,
  liveRequests,
  supervisedRuns,
  useSupervised,
} from "../../../../lib/code/supervision";
import { CodeSpaceMark } from "../../../code/CodeSpaceMark";
import { EmptyState } from "../../../ui/EmptyState";
import { StackHeader } from "../../StackHeader";

/** What a run's phase says to the person, in a word or two. */
export function phaseLabel(run: RunMirror, waiting: boolean) {
  if (run.status !== "running") return t("Ended");
  if (waiting || run.phase === "waiting") return t("Waiting for you");
  if (run.phase === "working") return t("Working");
  return t("Ready to review");
}

/**
 * The code runs another device runs (lot C6.3): the ones that wait on the
 * person first, then the ones that work, then the ones that ended. What the
 * last synchronisation brought; read again when a pass brings more.
 */
export function CodeRunsScreen({
  onBack,
  onOpenRun,
  onOpenKeys,
}: {
  onBack: () => void;
  onOpenRun: (runId: string) => void;
  onOpenKeys: () => void;
}) {
  const mirrors = useSupervised<RunMirror[]>(listRunMirrors, []);
  const requests = useSupervised<ApprovalRequest[]>(listApprovalRequests, []);
  const keys = useSupervised<ApprovalKey[]>(listApprovalKeys, []);
  const runs = supervisedRuns(mirrors.data);
  const ownKey = keys.data.find((key) => key.here && !key.revokedAt);
  const waitingOf = (run: RunMirror) =>
    liveRequests(requests.data, run.runId).some((r) => r.status === "open" && !r.answeredHere);

  return (
    <div className="mobile-screen-root code-phone">
      <StackHeader
        title={t("Code runs")}
        titleContent={<CodeSpaceMark size={16} label={t("Code runs")} />}
        onBack={onBack}
        trailing={
          <button type="button" className="code-phone-header-action" onClick={onOpenKeys}>
            {t("Approvals")}
          </button>
        }
      />
      <div className="mobile-settings-scroll">
        {keys.loaded && !ownKey ? (
          <button type="button" className="code-phone-banner" onClick={onOpenKeys}>
            <span className="code-phone-banner-title">{t("Set up approvals on this phone")}</span>
            <span className="code-phone-banner-text">
              {t("You will compare a fingerprint with your Mac, then answer runs with Face ID.")}
            </span>
          </button>
        ) : null}
        {mirrors.failed ? (
          <EmptyState
            size="compact"
            tone="error"
            title={t("The runs could not be read.")}
            description={t("They come back with the next synchronisation.")}
          />
        ) : mirrors.loaded && runs.length === 0 ? (
          <EmptyState
            size="compact"
            title={t("No run to follow")}
            description={t(
              "A code run started on your Mac shows here once your account synchronises.",
            )}
          />
        ) : (
          <ul className="code-phone-runs" aria-label={t("Code runs")}>
            {runs.map((run) => {
              const waiting = waitingOf(run);
              return (
                <li key={run.id}>
                  <button
                    type="button"
                    className="code-phone-run-row"
                    data-waiting={waiting ? "true" : undefined}
                    data-ended={run.status !== "running" ? "true" : undefined}
                    onClick={() => onOpenRun(run.runId)}
                  >
                    <span className="code-phone-run-title">
                      {run.title || run.project || t("Untitled run")}
                    </span>
                    <span className="code-phone-run-meta">
                      <span className="code-phone-phase">{phaseLabel(run, waiting)}</span>
                      {run.project ? <span>{run.project}</span> : null}
                      <span>{t("Step {count}", { count: run.stepCount })}</span>
                      <span>{formatUsd(run.spentUsd)}</span>
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </div>
  );
}
