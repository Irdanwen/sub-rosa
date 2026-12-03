import { IconArrowRotateClockwise } from "central-icons/IconArrowRotateClockwise";
import { IconArrowUndoUp } from "central-icons/IconArrowUndoUp";
import { IconBubbleText } from "central-icons/IconBubbleText";
import { IconCheckmark1Small } from "central-icons/IconCheckmark1Small";
import { useCallback, useEffect, useRef, useState } from "react";
import { workingDirDisplayName } from "../../lib/agent-session-working-dir";
import {
  type CodeReviewChanges,
  type CodeReviewLeftOut,
  codeReviewChanges,
  diffLineKind,
  type FileChange,
  keepChange,
  repositoryNoticeText,
  revertChange,
  stopCodeMode,
} from "../../lib/code-mode";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";
import {
  FileHunks,
  HunkReviewBar,
  reviewableByHunk,
  useHunkReview,
} from "../code/review/HunkReview";
import { AppearedRepositories } from "../code/review/AppearedRepositories";
import { LearnedRules } from "../code/review/LearnedRules";
import { ReviewSidePanel } from "../code/review/ReviewSidePanel";
import { ConfirmDialog } from "../ui/ConfirmDialog";

function statusLabel(status: FileChange["status"]): string {
  switch (status) {
    case "added":
      return t("Added");
    case "deleted":
      return t("Deleted");
    default:
      return t("Modified");
  }
}

/** How many left-out paths or nested repositories the panel lists. */
const LISTED_AT_MOST = 50;

function leftOutLabel(why: CodeReviewLeftOut["why"]): string {
  switch (why) {
    case "whole":
      return t("(ignored at the start with too many files to list: left out whole)");
    case "over_cap":
      return t("(ignored since the start, with more files than one comparison reads)");
    case "not_added":
      return t("(could not be read)");
    case "complained":
      return t("(git reported something it skipped here, without saying what)");
    case "nested":
      return t("(a repository of its own until now: its files were not compared)");
    case "failed":
      return t("(the folder could not be read at all just now: nothing was compared)");
    case "more":
      return t("(and more, not listed here)");
    case "set_aside":
      return t("(set aside by a rewind that stopped midway: kept in the timeline, not compared)");
    case "inside_git":
      return t(
        "(a git repository appeared here during the work: it was not removed. If it is not yours, delete it)",
      );
    case "git_moved":
      return t(
        "(your repository's git folder was moved or replaced: it is never compared, and nothing is put back until it is back where it was)",
      );
    case "git_unverified":
      return t(
        "(this folder's git repository is not verified since an update: nothing is put back until you confirm it is yours)",
      );
    case "git_moved_new":
      return t(
        "(a git folder that is not yours, moved: never compared, never removed, and it does not stop a rewind of the rest)",
      );
    case "discard_stopped":
      return t(
        "(a .git you were removing when the app stopped: finished from its archive, put back where it was, or left here as an ordinary folder you can delete; named on the whole folder, its record cannot be read: set it aside with subrosa-code timeline set-aside-discard)",
      );
    case "repo_moved":
      return t(
        "(the branch, index or commit of your repository here moved during this call: a rewind puts its files back as before the call, even after a git checkout of yours; keep them by rewinding with --keep-moved-repos, or run your git command again)",
      );
    case "git_print_cut":
      return t(
        "(more git files than one comparison reads, or out of time: what git runs here was not checked, look at it before your next git command)",
      );
    case "git_gone":
      return t(
        "(a repository of yours nested here is gone: its working files are kept in the timeline, and going back to an earlier step puts them back)",
      );
    case "git_changed":
      return t(
        "(something git runs or reads as rules changed here: look at it before your next git command)",
      );
    default:
      return t("(ignored since the start, over 10 MB)");
  }
}

function Diff({ change }: { change: FileChange }) {
  if (change.sensitive) {
    return <p className="code-review-note">{t("Sensitive file: its content is not shown.")}</p>;
  }
  if (change.binary || !change.diff) {
    return (
      <p className="code-review-note">
        {change.revertible ? t("Binary file, no preview.") : t("Too large to preview or revert.")}
      </p>
    );
  }
  const lines = change.diff.replace(/\n$/, "").split("\n");
  return (
    <pre className="code-review-diff">
      {lines.map((line, index) => (
        // Lines of one diff never reorder, so their position is their identity.
        // biome-ignore lint/suspicious/noArrayIndexKey: a diff is static text
        <span key={index} data-kind={diffLineKind(line)}>
          {line || " "}
        </span>
      ))}
      {change.truncated ? <span data-kind="hunk">{t("The diff is cut here.")}</span> : null}
    </pre>
  );
}

/**
 * The review of a chat in Code mode (ADR-0090): every file changed in the
 * working folder since the mode started, its diff, and keep or revert. A
 * revert asks once more, because it throws the change away. Rust decides
 * what may be reverted; this panel only names the file.
 */
export function CodeReviewPanel({
  sessionId,
  folder,
  onClose,
}: {
  sessionId: string;
  folder: string;
  onClose: () => void;
}) {
  const [review, setReview] = useState<CodeReviewChanges | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busyPath, setBusyPath] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  // From a branch, turning the mode off stops the run of the chat it came
  // from: asked first (ADR-0153).
  const [confirmingStop, setConfirmingStop] = useState(false);
  const [open, setOpen] = useState<Set<string>>(new Set());

  const load = useCallback(() => {
    setLoading(true);
    setError(null);
    void codeReviewChanges(sessionId)
      .then((next) => {
        setReview(next);
        // The first files open; a long list starts folded.
        setOpen(
          (current) =>
            new Set(
              current.size > 0 ? current : next.changes.slice(0, 3).map((change) => change.path),
            ),
        );
      })
      .catch((cause) => setError(messageFromError(cause)))
      .finally(() => setLoading(false));
  }, [sessionId]);

  useEffect(load, [load]);

  const act = (path: string, action: (sessionId: string, path: string) => Promise<void>) => {
    setBusyPath(path);
    setConfirming(null);
    setError(null);
    void action(sessionId, path)
      .then(load)
      .catch((cause) => setError(messageFromError(cause)))
      .finally(() => setBusyPath(null));
  };

  const keepAll = async () => {
    for (const change of review?.changes ?? []) {
      setBusyPath(change.path);
      try {
        await keepChange(sessionId, change.path);
      } catch (cause) {
        setError(messageFromError(cause));
        break;
      }
    }
    setBusyPath(null);
    load();
  };

  const stop = () =>
    stopCodeMode(sessionId)
      .then(onClose)
      .catch((cause) => setError(messageFromError(cause)));
  const fromFork = review?.status.fromFork === true;

  const changes = review?.changes ?? [];
  const panel = useRef<HTMLElement>(null);
  // Hunk by hunk, from the keyboard (lot C2.2), while the focus is in the
  // panel.
  const hunks = useHunkReview({
    scope: panel,
    sessionId,
    changes,
    open,
    setOpen,
    reload: load,
    setError,
  });
  const toggle = (path: string) =>
    setOpen((current) => {
      const next = new Set(current);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });

  return (
    <>
      <ReviewSidePanel
        panelRef={panel}
        onClose={onClose}
        title={t("Changes in {folder}", { folder: workingDirDisplayName(folder) })}
        description={
          repositoryNoticeText(review?.status.repositoryNotice) ??
          (review?.status.base === "git"
            ? t("Compared with the folder as it was when Code mode started, using git.")
            : t("Compared with a copy of the folder taken when Code mode started."))
        }
        footer={
          <>
            <button
              type="button"
              className="btn btn-ghost code-review-off"
              onClick={() => (fromFork ? setConfirmingStop(true) : void stop())}
            >
              {t("Turn Code mode off")}
            </button>
            <button
              type="button"
              className="btn btn-secondary"
              disabled={hunks.comments.size === 0}
              title={t("Send your comments to the assistant as your next message")}
              onClick={hunks.sendComments}
            >
              <IconBubbleText size={14} aria-hidden />
              {hunks.comments.size === 0
                ? t("Ask for a fix")
                : t("Ask for a fix ({count})", { count: hunks.comments.size })}
            </button>
            <button type="button" className="btn btn-secondary" disabled={loading} onClick={load}>
              <IconArrowRotateClockwise size={14} aria-hidden />
              {t("Refresh")}
            </button>
            <button
              type="button"
              className="btn btn-secondary"
              disabled={loading || busyPath !== null || changes.length === 0}
              onClick={() => void keepAll()}
            >
              <IconCheckmark1Small size={14} aria-hidden />
              {t("Keep all")}
            </button>
          </>
        }
      >
        <div className="code-review-body">
          {error ? (
            <p className="code-review-error" role="alert">
              {error}
            </p>
          ) : null}
          {loading && !review ? (
            <p className="code-review-note">{t("Reading the folder")}</p>
          ) : null}
          {review ? (
            <AppearedRepositories
              sessionId={sessionId}
              paths={review.appearedRepositories ?? []}
              unchecked={review.repositoriesUnchecked ?? false}
              onKept={load}
            />
          ) : null}
          <LearnedRules sessionId={sessionId} />
          {changes.length > 0 ? <HunkReviewBar review={hunks} /> : null}
          {review && changes.length === 0 ? (
            <p className="code-review-note">{t("No changes since Code mode started.")}</p>
          ) : null}
          {review?.attributesChanged ? (
            <p className="code-review-note" role="note">
              {t(
                "The attributes files (.gitattributes) changed since Code mode started. Which files go through a filter is read from the commit it started on.",
              )}
            </p>
          ) : null}
          {review?.globalConfigUnread ? (
            <p className="code-review-note" role="note">
              {t(
                "Some of your global git settings could not be read, so files you ignore everywhere may be listed here.",
              )}
            </p>
          ) : null}
          {review?.leftOut && review.leftOut.length > 0 ? (
            <div className="code-review-note" role="note">
              <p>{t("These are not in the comparison, so a change in them is not listed:")}</p>
              <ul>
                {review.leftOut.slice(0, LISTED_AT_MOST).map((left) => (
                  <li key={`${left.why}:${left.path}`}>
                    <span className="code-review-path">{left.path}</span> {leftOutLabel(left.why)}
                  </li>
                ))}
              </ul>
              {review.leftOut.length > LISTED_AT_MOST ? (
                <p>
                  {t("And {count} more, not listed here.", {
                    count: review.leftOut.length - LISTED_AT_MOST,
                  })}
                </p>
              ) : null}
            </div>
          ) : null}
          {review?.nestedRepositories && review.nestedRepositories.length > 0 ? (
            <div className="code-review-note" role="note">
              <p>
                {t(
                  "These folders are git repositories of their own, so nothing inside them is compared:",
                )}
              </p>
              <ul>
                {review.nestedRepositories.slice(0, LISTED_AT_MOST).map((path) => (
                  <li key={path}>
                    <span className="code-review-path">{path}</span>
                  </li>
                ))}
              </ul>
              {review.nestedRepositories.length > LISTED_AT_MOST ? (
                <p>
                  {t("And {count} more, not listed here.", {
                    count: review.nestedRepositories.length - LISTED_AT_MOST,
                  })}
                </p>
              ) : null}
            </div>
          ) : null}
          {review?.truncated ? (
            <p className="code-review-note">
              {t("Only the first files are listed. Keep or revert some to see the rest.")}
            </p>
          ) : null}
          <ul className="code-review-files">
            {changes.map((change) => {
              const expanded = open.has(change.path);
              const busy = busyPath === change.path;
              return (
                <li key={change.path} className="code-review-file" data-status={change.status}>
                  <div className="code-review-file-head">
                    <button
                      type="button"
                      className="code-review-file-name"
                      aria-expanded={expanded}
                      onClick={() => toggle(change.path)}
                    >
                      <span className="code-review-status">{statusLabel(change.status)}</span>
                      <span className="code-review-path">{change.path}</span>
                      {change.runs ? (
                        <span
                          className="code-hunk-risk"
                          data-risk="high"
                          title={t(
                            "This file runs on your side, outside the sandbox: your shell runs it when you enter the folder, or git when you commit.",
                          )}
                        >
                          {t("Runs on your side")}
                        </span>
                      ) : null}
                      {!change.runs &&
                      (hunks.byPath.get(change.path) ?? []).length > 0 &&
                      (hunks.byPath.get(change.path) ?? []).every(
                        (hunk) => hunk.risk === "shape",
                      ) ? (
                        <span className="code-hunk-risk" data-risk="shape">
                          {t("Shape only")}
                        </span>
                      ) : null}
                      {change.binary ? null : (
                        <span className="code-review-counts">
                          <span data-kind="add">+{change.additions}</span>{" "}
                          <span data-kind="remove">-{change.deletions}</span>
                        </span>
                      )}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost"
                      disabled={busy}
                      onClick={() => act(change.path, keepChange)}
                    >
                      <IconCheckmark1Small size={14} aria-hidden />
                      {t("Keep")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost code-review-revert"
                      disabled={busy || !change.revertible}
                      data-confirming={confirming === change.path ? "true" : undefined}
                      title={
                        change.revertible
                          ? undefined
                          : change.notRevertible === "filtered"
                            ? t(
                                "This file goes through a filter of the repository (Git LFS, for example). Put it back with git.",
                              )
                            : change.notRevertible === "git_too_old"
                              ? t(
                                  "Telling which files go through a filter needs git 2.40 or later. Update git to revert this file here.",
                                )
                              : t("No copy of this file was kept, so it cannot be reverted here.")
                      }
                      onClick={() =>
                        confirming === change.path
                          ? act(change.path, revertChange)
                          : setConfirming(change.path)
                      }
                    >
                      <IconArrowUndoUp size={14} aria-hidden />
                      {confirming === change.path ? t("Revert this file?") : t("Revert")}
                    </button>
                  </div>
                  {expanded ? (
                    reviewableByHunk(change) ? (
                      <FileHunks path={change.path} review={hunks} />
                    ) : (
                      <Diff change={change} />
                    )
                  ) : null}
                </li>
              );
            })}
          </ul>
        </div>
      </ReviewSidePanel>
      <ConfirmDialog
        open={confirmingStop}
        onClose={() => setConfirmingStop(false)}
        onConfirm={stop}
        destructive
        title={t("Turn Code mode off for the chat this branch came from?")}
        description={t(
          "This branch shares the Code mode run of the chat it came from. Turning Code mode off stops that run, so the original chat leaves Code mode too. Its messages and your files stay as they are.",
        )}
        confirmLabel={t("Turn Code mode off")}
      />
    </>
  );
}
