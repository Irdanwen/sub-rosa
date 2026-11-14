import "../../../styles/code-rail.css";
import { IconArrowRotateClockwise } from "central-icons/IconArrowRotateClockwise";
import { IconArrowUndoUp } from "central-icons/IconArrowUndoUp";
import { type ReactNode, useCallback, useEffect, useMemo, useState } from "react";
import { toolRowLabel } from "../../../lib/agent-tool-label-text";
import { toolActivityLabel } from "../../../lib/agent-tool-labels";
import { formatUsd } from "../../../lib/carpe-diem-billing";
import { currentChatSeams } from "../../../lib/code/chat-seams";
import { turnsBackToCall } from "../../../lib/code/conversation-rewind";
import {
  type CodeTimeline,
  codeTimeline,
  type RailItem,
  type RewindReport,
  railItems,
  errorCode,
  restoreKept,
  rewindCode,
  setAsideJournals,
  type TimelineStep,
  uncertainAfter,
} from "../../../lib/code/timeline";
import { messageFromError } from "../../../lib/errors";
import { rewindConversation } from "../../../lib/hermes-turn-rewrite-actions";
import { intlLocale, t } from "../../../lib/i18n";

/*
 * The run's rail (lot C2.3): its steps in order, each with what it changed
 * and what it cost, and a way back to any of them for the code, the
 * conversation or both. Steps that changed nothing visible are one line;
 * steps a rewind took away stay, folded and struck, and can be restored.
 * Rust restores the folder (`code_timeline_restore`, ADR-0124); the
 * runtime's `/undo` backs the conversation up.
 *
 * No motion: a rail is read, not watched.
 */

type Target = "code" | "conversation" | "both";

function stepLabel(step: TimelineStep): string {
  if (step.attribution === "hand") return t("Changed by hand");
  if (step.attribution === "background") return t("Changed by a background process");
  return toolRowLabel(toolActivityLabel(step.toolName), false);
}

function filesLabel(count: number): string {
  return count === 1 ? t("1 file") : t("{count} files", { count });
}

function timeOf(at: string): string {
  const date = new Date(at);
  return Number.isNaN(date.getTime())
    ? ""
    : date.toLocaleTimeString(intlLocale(), { hour: "2-digit", minute: "2-digit" });
}

/** Whether the conversation can go back to a step, and by how much. */
function conversationBack(sessionId: string, step: TimelineStep): number | string {
  const seams = currentChatSeams();
  if (!seams) return t("Open the chat to go back in the conversation.");
  if (!step.toolCallId) return t("This step was not made by the assistant in this chat.");
  const turns = turnsBackToCall(seams.storedMessages(sessionId), step.toolCallId);
  if (turns === undefined) return t("This step's message is no longer in the conversation.");
  return turns;
}

function names(list: string[] | undefined): string {
  return (list ?? []).join(", ");
}

/** Everything a rewind says, each line only when it has something, and
 * the versions it set aside with a way to put each back (audit P2, M-3). */
function ReportView({ sessionId, report }: { sessionId: string; report: RewindReport }) {
  const [restored, setRestored] = useState<Set<string>>(new Set());
  const [error, setError] = useState<string | null>(null);
  const lines: { key: string; text: string; tone?: "danger" }[] = [];
  const add = (
    key: string,
    list: string[] | undefined,
    text: (files: string) => string,
    tone?: "danger",
  ) => {
    if (list && list.length > 0) lines.push({ key, text: text(names(list)), tone });
  };
  add("keptByHand", report.keptByHand, (files) => t("Kept as you left them: {files}", { files }));
  add("keptUncertain", report.keptUncertain, (files) =>
    t("Kept because they may not be the assistant's: {files}", { files }),
  );
  add(
    "refused",
    report.refused,
    (files) => t("Could not be put back: {files}", { files }),
    "danger",
  );
  add(
    "gone",
    report.gone,
    (files) => t("No longer kept in the timeline, so not put back: {files}", { files }),
    "danger",
  );
  add("changedSince", report.changedSince, (files) =>
    t("Changed since the rewind looked, left as they are: {files}", { files }),
  );
  add(
    "notSeen",
    report.notSeen?.map((item) => item.path),
    (files) => t("Not seen by the rewind, left as they are: {files}", { files }),
  );
  add("keptLate", report.keptLate, (files) =>
    t("Recorded late, left as they are: {files}", { files }),
  );
  add("lateUnproven", report.lateUnproven, (files) =>
    t("Seen late without proof of who changed them, left as they are: {files}", { files }),
  );
  add("asideChanged", report.asideChanged, (files) =>
    t("Changed while set aside, kept as they are: {files}", { files }),
  );
  add(
    "notSettled",
    report.notSettled,
    (files) => t("Not settled, look at them: {files}", { files }),
    "danger",
  );
  add("nestedRepositories", report.nestedRepositories, (files) =>
    t("Repositories of their own, not put back: {files}", { files }),
  );
  add("renamedBack", report.renamedBack, (files) =>
    t("Your repositories moved back to their names: {files}", { files }),
  );
  add(
    "nestedGitMissing",
    report.nestedGitMissing,
    (files) => t("Repositories whose git folder is missing, not made again: {files}", { files }),
    "danger",
  );
  add("foreignGit", report.foreignGit, (files) =>
    t("Git folders that are not yours, left in place: {files}", { files }),
  );
  add("differsFromCommit", report.differsFromCommit, (files) =>
    t("Different from the commit the run started on: {files}", { files }),
  );
  add("unreadIndex", report.unreadIndex, (files) =>
    t("Your repository's index could not be read for: {files}", { files }),
  );
  add("movedRepos", report.movedRepos, (files) =>
    t("Repositories whose branch or commit moved during the run: {files}", { files }),
  );
  add("keptMovedRepo", report.keptMovedRepo, (files) =>
    t("Kept as your git left them: {files}", { files }),
  );
  const notes = [
    report.foreignGitNote,
    report.differsFromCommitNote,
    report.unreadIndexNote,
    report.movedReposNote,
  ].filter((note): note is string => Boolean(note));
  const kept = Object.entries(report.keptIds ?? {});

  const putBack = (name: string, id: string) => {
    setError(null);
    void restoreKept(sessionId, id)
      .then(() => setRestored((current) => new Set(current).add(name)))
      .catch((cause) => setError(messageFromError(cause)));
  };

  return (
    <div className="code-rail-report" role="status">
      <p>
        {t("Back at step {step}. Files put back: {restored}. Files removed: {removed}.", {
          step: report.to,
          restored: report.restored.length,
          removed: report.removed.length,
        })}
      </p>
      {lines.map((line) => (
        <p key={line.key} data-tone={line.tone}>
          {line.text}
        </p>
      ))}
      {report.emptyFoldersUnknown ? (
        <p>{t("Some folders the rewind emptied may still be there.")}</p>
      ) : null}
      {notes.map((note) => (
        <p key={note}>{note}</p>
      ))}
      {kept.length > 0 ? (
        <div className="code-rail-kept">
          <p>{t("Your versions of these files were set aside in the timeline, not lost:")}</p>
          <ul>
            {kept.map(([name, id]) => (
              <li key={name}>
                <span className="code-tool-path">{name}</span>{" "}
                {restored.has(name) ? (
                  <span>{t("Put back")}</span>
                ) : (
                  <button type="button" className="btn btn-ghost" onClick={() => putBack(name, id)}>
                    {t("Put this version back")}
                  </button>
                )}
              </li>
            ))}
          </ul>
        </div>
      ) : null}
      {report.interrupted ? <p data-tone="danger">{report.interrupted}</p> : null}
      {report.backgroundAlive ? (
        <p>{t("A background process of the run is still running and may write again.")}</p>
      ) : null}
      {error ? (
        <p data-tone="danger" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}

function Chooser({
  sessionId,
  step,
  timeline,
  onDone,
  onCancel,
}: {
  sessionId: string;
  step: TimelineStep;
  timeline: CodeTimeline;
  onDone: (report: RewindReport | null, note: string | null) => void;
  onCancel: () => void;
}) {
  const conversation = conversationBack(sessionId, step);
  const canConverse = typeof conversation === "number";
  const [target, setTarget] = useState<Target>("code");
  const uncertain = uncertainAfter(timeline.steps, step.n);
  const [includeUncertain, setIncludeUncertain] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [unreadable, setUnreadable] = useState(false);

  const go = async () => {
    setError(null);
    setUnreadable(false);
    // Both, or the conversation, only while the assistant rests: the code
    // must not go back without the conversation (audit P2, B-4).
    const seams = currentChatSeams();
    if (target !== "code" && seams?.isBusy(sessionId)) {
      setError(t("Wait for the assistant to finish, then go back."));
      return;
    }
    setBusy(true);
    let report: RewindReport | null = null;
    try {
      if (target !== "conversation") {
        report = await rewindCode(sessionId, step.n, includeUncertain);
      }
      let note: string | null = null;
      if (target !== "code" && typeof conversation === "number") {
        const seams = currentChatSeams();
        if (seams && conversation > 0) {
          await rewindConversation(seams, sessionId, conversation);
          note = t("The conversation is back at this step. Your next message continues from here.");
        } else {
          note = t("The conversation already ends at this step.");
        }
      }
      onDone(report, note);
    } catch (cause) {
      const message = messageFromError(cause);
      setUnreadable(errorCode(cause) === "code_timeline_journal_unreadable");
      setError(
        report
          ? t("The code is back at step {step}, but not the conversation: {reason}", {
              step: step.n,
              reason: message,
            })
          : message,
      );
      if (report) onDone(report, null);
    } finally {
      setBusy(false);
    }
  };

  const options: { value: Target; label: string }[] = [
    { value: "code", label: t("Code") },
    { value: "conversation", label: t("Conversation") },
    { value: "both", label: t("Both") },
  ];
  return (
    <div className="code-rail-chooser">
      <fieldset>
        <legend>{t("What goes back to step {step}?", { step: step.n })}</legend>
        {options.map((option) => (
          <label key={option.value}>
            <input
              type="radio"
              name={`rewind-${step.n}`}
              value={option.value}
              checked={target === option.value}
              disabled={option.value !== "code" && !canConverse}
              onChange={() => setTarget(option.value)}
            />
            {option.label}
          </label>
        ))}
      </fieldset>
      {canConverse ? null : <p className="code-rail-note">{conversation}</p>}
      {target !== "conversation" && uncertain.length > 0 ? (
        <label className="code-rail-uncertain">
          <input
            type="checkbox"
            checked={includeUncertain}
            onChange={(event) => setIncludeUncertain(event.target.checked)}
          />
          {uncertain.length === 1
            ? t("Also undo 1 change that may not be the assistant's")
            : t("Also undo {count} changes that may not be the assistant's", {
                count: uncertain.length,
              })}
        </label>
      ) : null}
      {error ? (
        <p className="code-rail-note" data-tone="danger" role="alert">
          {error}
        </p>
      ) : null}
      {unreadable ? (
        <button
          type="button"
          className="btn btn-ghost"
          onClick={() =>
            void setAsideJournals(sessionId)
              .then(() => {
                setUnreadable(false);
                setError(t("The unreadable records are set aside. Go back again."));
              })
              .catch((cause) => setError(messageFromError(cause)))
          }
        >
          {t("Set the unreadable records aside")}
        </button>
      ) : null}
      <div className="code-rail-chooser-actions">
        <button type="button" className="btn btn-ghost" onClick={onCancel}>
          {t("Cancel")}
        </button>
        <button
          type="button"
          className="btn btn-secondary"
          disabled={busy}
          onClick={() => void go()}
        >
          <IconArrowUndoUp size={14} aria-hidden />
          {t("Go back to step {step}", { step: step.n })}
        </button>
      </div>
    </div>
  );
}

function StepLine({
  step,
  badges,
  action,
}: {
  step: TimelineStep;
  badges?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="code-rail-line">
      <span className="code-rail-number">{step.n}</span>
      <span className="code-rail-label">{stepLabel(step)}</span>
      {step.files.length > 0 ? (
        <span className="code-rail-files" title={step.files.join("\n")}>
          {filesLabel(step.files.length)}
        </span>
      ) : null}
      {step.costUsd ? <span className="code-rail-cost">{formatUsd(step.costUsd)}</span> : null}
      {badges}
      <span className="code-rail-time">{timeOf(step.at)}</span>
      {action}
    </div>
  );
}

/** The rail of the chat's run. */
export function StepRail({
  sessionId,
  rewindTo,
  rewindAt,
}: {
  sessionId: string;
  rewindTo?: number;
  rewindAt?: number;
}) {
  const [timeline, setTimeline] = useState<CodeTimeline | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [choosing, setChoosing] = useState<number | null>(null);
  const [report, setReport] = useState<RewindReport | null>(null);
  const [note, setNote] = useState<string | null>(null);

  const load = useCallback(() => {
    setError(null);
    void codeTimeline(sessionId)
      .then(setTimeline)
      .catch((cause) => setError(messageFromError(cause)));
  }, [sessionId]);
  useEffect(load, [load]);

  // ⌘Z (lot C2.7) opens the way back on the step before the last one.
  useEffect(() => {
    if (rewindTo !== undefined && rewindAt !== undefined) setChoosing(rewindTo);
  }, [rewindTo, rewindAt]);
  const items = useMemo(() => (timeline ? railItems(timeline) : []), [timeline]);
  const byN = useMemo(
    () => new Map((timeline?.steps ?? []).map((step) => [step.n, step])),
    [timeline],
  );

  const restore = (to: number) => {
    setError(null);
    void rewindCode(sessionId, to, false)
      .then((done) => {
        setReport(done);
        setNote(null);
        load();
      })
      .catch((cause) => setError(messageFromError(cause)));
  };

  const goBack = (step: TimelineStep) => (
    <button
      type="button"
      className="btn btn-ghost code-rail-go"
      aria-expanded={choosing === step.n}
      onClick={() => setChoosing(choosing === step.n ? null : step.n)}
    >
      {t("Go back here")}
    </button>
  );

  const chooser = (step: TimelineStep) =>
    choosing === step.n && timeline ? (
      <Chooser
        sessionId={sessionId}
        step={step}
        timeline={timeline}
        onCancel={() => setChoosing(null)}
        onDone={(done, said) => {
          setChoosing(null);
          setReport(done);
          setNote(said);
          load();
        }}
      />
    ) : null;

  const render = (item: RailItem) => {
    switch (item.kind) {
      case "start":
        return (
          <li key="start" data-kind="start" data-step={item.step.n}>
            <div className="code-rail-line">
              <span className="code-rail-number">0</span>
              <span className="code-rail-label">{t("Start of the run")}</span>
              <span className="code-rail-time">{timeOf(item.step.at)}</span>
              {goBack(item.step)}
            </div>
            {chooser(item.step)}
          </li>
        );
      case "step":
        return (
          <li key={item.step.n} data-kind="step" data-step={item.step.n}>
            <StepLine
              step={item.step}
              badges={
                <>
                  {item.uncertain ? (
                    <span
                      className="code-rail-badge"
                      title={t("Some of its files may have been changed by something else.")}
                    >
                      {t("Uncertain")}
                    </span>
                  ) : null}
                  {item.partial ? (
                    <span
                      className="code-rail-badge"
                      title={t("Some paths stayed hidden from the timeline during this step.")}
                    >
                      {t("Partial")}
                    </span>
                  ) : null}
                </>
              }
              action={item.step.attribution === "hand" ? null : goBack(item.step)}
            />
            {chooser(item.step)}
          </li>
        );
      case "quiet":
        return (
          <li key={`quiet-${item.steps[0]?.n}`} data-kind="quiet" data-step={item.steps[0]?.n}>
            <div
              className="code-rail-line"
              title={t("Some paths stayed hidden from the timeline during them.")}
            >
              <span className="code-rail-number">
                {item.steps.length === 1
                  ? item.steps[0]?.n
                  : `${item.steps[0]?.n}-${item.steps[item.steps.length - 1]?.n}`}
              </span>
              <span className="code-rail-label">
                {item.calls === 1
                  ? t("1 call changed nothing visible")
                  : t("{count} calls changed nothing visible", { count: item.calls })}
              </span>
            </div>
          </li>
        );
      case "rewind": {
        const to = item.step.rewoundTo ?? 0;
        return (
          <li key={item.step.n} data-kind="rewind" data-step={item.step.n}>
            <div className="code-rail-line">
              <span className="code-rail-number">{item.step.n}</span>
              <span className="code-rail-label">{t("Went back to step {step}", { step: to })}</span>
              <span className="code-rail-time">{timeOf(item.step.at)}</span>
            </div>
          </li>
        );
      }
      case "undone":
        return (
          <li key={`undone-${item.steps[0]?.n}`} data-kind="undone" data-step={item.steps[0]?.n}>
            <details className="code-rail-undone">
              <summary>
                {item.steps.length === 1
                  ? t("1 step undone")
                  : t("{count} steps undone", { count: item.steps.length })}
              </summary>
              <ol className="code-rail-undone-steps">
                {item.steps.map((step) => (
                  <li key={step.n}>
                    <StepLine step={step} />
                  </li>
                ))}
              </ol>
              <button
                type="button"
                className="btn btn-ghost"
                disabled={!byN.has(item.restoreTo)}
                onClick={() => restore(item.restoreTo)}
              >
                <IconArrowRotateClockwise size={14} aria-hidden />
                {item.steps.length === 1 ? t("Restore this step") : t("Restore these steps")}
              </button>
            </details>
          </li>
        );
      default:
        return null;
    }
  };

  return (
    <div className="code-rail">
      {error ? (
        <p className="code-rail-note" data-tone="danger" role="alert">
          {error}
        </p>
      ) : null}
      {report ? <ReportView sessionId={sessionId} report={report} /> : null}
      {note ? (
        <p className="code-rail-note" role="status">
          {note}
        </p>
      ) : null}
      {timeline && !timeline.run ? (
        <p className="code-rail-note">{t("This chat has no steps yet.")}</p>
      ) : null}
      <ol className="code-rail-steps">{items.map(render)}</ol>
      <button type="button" className="btn btn-ghost code-rail-refresh" onClick={load}>
        <IconArrowRotateClockwise size={14} aria-hidden />
        {t("Refresh")}
      </button>
    </div>
  );
}
