import "../../../styles/code-git.css";
import { IconArrowRotateClockwise } from "central-icons/IconArrowRotateClockwise";
import { IconBranch } from "central-icons/IconBranch";
import { IconCommits } from "central-icons/IconCommits";
import { IconSparkle } from "central-icons/IconSparkle";
import { useCallback, useEffect, useState } from "react";
import {
  blockerText,
  type GitEntry,
  gitBranch,
  gitCommit,
  gitProposeMessage,
  gitStage,
  gitStash,
  gitStatus,
  isStaged,
  isUnstaged,
  type PanelStatus,
  type Readiness,
} from "../../../lib/code/git";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import { GithubSection } from "./GithubSection";

/**
 * Code mode's git panel (lot C5.1), a tab of the dock. The status, staging
 * (whole files here; one part at a time from the review, whose "Keep" can
 * stage), a commit with a message the model proposes and the person edits,
 * branches and the stash. The app commits, outside the sandbox, only when
 * the person clicks: in Sandboxed mode the assistant cannot write `.git`,
 * so this is how a run's work is committed. Rust refuses the commit while
 * the review shows a repository that appeared or a file that runs on the
 * person's side, not reviewed yet.
 */
export function GitPanel({ sessionId }: { sessionId: string }) {
  const [panel, setPanel] = useState<PanelStatus | null>(null);
  const [readiness, setReadiness] = useState<Readiness | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [runHooks, setRunHooks] = useState(false);
  const [branchName, setBranchName] = useState("");
  const [stashMessage, setStashMessage] = useState("");
  // Without a sandbox, a gesture that may run a program of the repository's
  // configuration takes a second click that says so (audit of P5, D2).
  const [confirming, setConfirming] = useState<string | null>(null);

  const load = useCallback(async () => {
    setError(null);
    try {
      const next = await gitStatus(sessionId);
      setPanel(next);
      setReadiness(next.readiness);
    } catch (cause) {
      setError(messageFromError(cause));
    }
  }, [sessionId]);
  useEffect(() => {
    void load();
  }, [load]);

  /** One gesture at a time; the panel reads the repository again after. */
  const run = async (work: () => Promise<unknown>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const said = await work();
      if (typeof said === "string") setNote(said);
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setBusy(false);
      await load();
    }
  };

  const status = panel?.status ?? null;
  if (panel && !status) {
    return (
      <div className="code-git">
        <p className="code-tool-note" role="status">
          {panel.notice === "code_git_unsafe_repository"
            ? t(
                "This repository's layout points outside it, so Sub Rosa does not write to it. Use your own git here.",
              )
            : t("This folder is not in a git repository.")}
        </p>
      </div>
    );
  }
  const staged = status?.entries.filter(isStaged) ?? [];
  const unstaged = status?.entries.filter(isUnstaged) ?? [];
  // With their hooks, every change of the run not reviewed holds it back.
  const blockers = (runHooks ? readiness?.hooksBlockers : readiness?.blockers) ?? [];
  const canCommit =
    !busy &&
    staged.length > 0 &&
    message.trim() !== "" &&
    blockers.length === 0 &&
    !readiness?.signs;

  const entryRow = (entry: GitEntry, stagedSide: boolean) => (
    <li key={`${stagedSide ? "s" : "u"}:${entry.path}`} className="code-git-entry">
      <code className="code-git-letter" data-conflict={entry.conflicted ? "true" : undefined}>
        {stagedSide ? entry.index : entry.untracked ? "?" : entry.worktree}
      </code>
      <span className="code-git-path">{entry.path}</span>
      <button
        type="button"
        className="btn btn-ghost"
        disabled={busy || entry.conflicted}
        onClick={() => void run(() => gitStage(sessionId, [entry.path], !stagedSide))}
      >
        {stagedSide ? t("Unstage") : t("Stage")}
      </button>
    </li>
  );

  return (
    <div className="code-git">
      <div className="code-git-head">
        <IconBranch size={14} aria-hidden />
        <strong>
          {status?.branch ?? (status?.detached ? t("No branch (detached)") : t("Loading"))}
        </strong>
        {panel && !panel.sandboxed ? (
          <span
            className="code-git-unsandboxed"
            title={t(
              "On this system nothing confines the panel's git: a program your repository's configuration names may run.",
            )}
          >
            {t("Not sandboxed")}
          </span>
        ) : null}
        {status && status.ahead > 0 ? (
          <span className="code-git-muted">
            {status.ahead === 1
              ? t("1 commit not pushed")
              : t("{count} commits not pushed", { count: status.ahead })}
          </span>
        ) : null}
        <button
          type="button"
          className="btn btn-ghost code-git-refresh"
          disabled={busy}
          onClick={() => void load()}
        >
          <IconArrowRotateClockwise size={14} aria-hidden />
          {t("Refresh")}
        </button>
      </div>
      <p className="code-git-muted">
        {t(
          "In Sandboxed mode the assistant cannot write the repository's .git: you commit here. Sub Rosa commits only when you click, and runs none of the repository's hooks unless you ask for them on that commit.",
        )}
      </p>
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

      <section className="code-git-section" aria-label={t("Changes")}>
        <h3 className="code-git-title">
          {t("Staged ({count})", { count: staged.length })}
          {staged.length > 0 ? (
            <button
              type="button"
              className="btn btn-ghost"
              disabled={busy}
              onClick={() =>
                void run(() =>
                  gitStage(
                    sessionId,
                    staged.map((entry) => entry.path),
                    false,
                  ),
                )
              }
            >
              {t("Unstage all")}
            </button>
          ) : null}
        </h3>
        <ul className="code-git-list">{staged.map((entry) => entryRow(entry, true))}</ul>
        <h3 className="code-git-title">
          {t("Not staged ({count})", { count: unstaged.length })}
          {unstaged.length > 0 ? (
            <button
              type="button"
              className="btn btn-ghost"
              disabled={busy}
              onClick={() =>
                void run(() =>
                  gitStage(
                    sessionId,
                    unstaged.filter((entry) => !entry.conflicted).map((entry) => entry.path),
                    true,
                  ),
                )
              }
            >
              {t("Stage all")}
            </button>
          ) : null}
        </h3>
        <ul className="code-git-list">{unstaged.map((entry) => entryRow(entry, false))}</ul>
        {status?.truncated ? (
          <p className="code-git-muted">{t("Only the first 2,000 files are listed.")}</p>
        ) : null}
        <p className="code-git-muted">
          {t(
            "To stage one part of a file, turn on Stage what I keep in Changes, then keep that part.",
          )}
        </p>
      </section>

      <section className="code-git-section" aria-label={t("Commit")}>
        <label className="code-git-label" htmlFor={`git-message-${sessionId}`}>
          {t("Commit message")}
        </label>
        <textarea
          id={`git-message-${sessionId}`}
          className="code-git-message"
          rows={4}
          value={message}
          placeholder={t("What this commit does")}
          onChange={(event) => setMessage(event.target.value)}
        />
        <div className="code-git-actions">
          <button
            type="button"
            className="btn btn-ghost"
            disabled={busy || staged.length === 0}
            onClick={() =>
              void run(async () => {
                setMessage(await gitProposeMessage(sessionId));
                return t("A message is proposed. Edit it as you like before you commit.");
              })
            }
          >
            <IconSparkle size={14} aria-hidden />
            {t("Propose a message")}
          </button>
          <label
            className="code-git-check"
            title={
              readiness?.hooksAllowed
                ? undefined
                : t("Your hooks run only in a project you trust as it is now.")
            }
          >
            <input
              type="checkbox"
              checked={runHooks}
              disabled={!readiness?.hooksAllowed}
              onChange={(event) => setRunHooks(event.target.checked)}
            />
            {t("Run my hooks for this commit")}
          </label>
          <p className="code-git-muted">
            {t("Your hooks run code of the project, including files git ignores.")}
          </p>
          <button
            type="button"
            className="btn btn-secondary"
            disabled={!canCommit}
            onClick={() =>
              void run(async () => {
                const done = await gitCommit(
                  sessionId,
                  message,
                  runHooks && !!readiness?.hooksAllowed,
                );
                setMessage("");
                setRunHooks(false);
                return t("Committed {commit}.", { commit: done.commit.slice(0, 10) });
              })
            }
          >
            <IconCommits size={14} aria-hidden />
            {t("Commit")}
          </button>
        </div>
        {blockers.length > 0 ? (
          <ul className="code-git-blockers" role="status">
            {blockers.map((blocker) => (
              <li key={blocker.code}>
                {blockerText(blocker)}
                {blocker.paths.length > 0 ? (
                  <span className="code-git-muted"> {blocker.paths.join(", ")}</span>
                ) : null}
              </li>
            ))}
          </ul>
        ) : null}
        {readiness?.signs ? (
          <p className="code-tool-note" data-tone="warning">
            {t(
              "This repository signs its commits, and Sub Rosa does not run your signing program. Commit from your own terminal.",
            )}
          </p>
        ) : null}
      </section>

      <section className="code-git-section" aria-label={t("Branches")}>
        <h3 className="code-git-title">{t("Branches")}</h3>
        <ul className="code-git-list">
          {(status?.branches ?? []).map((branch) => (
            <li key={branch.name} className="code-git-entry">
              <span className="code-git-path" data-current={branch.current ? "true" : undefined}>
                {branch.name}
              </span>
              {branch.current ? (
                <span className="code-git-muted">{t("Current")}</span>
              ) : (
                <button
                  type="button"
                  className="btn btn-ghost"
                  disabled={busy}
                  onClick={() => {
                    const key = `switch:${branch.name}`;
                    if (panel && !panel.sandboxed && confirming !== key) {
                      setConfirming(key);
                      return;
                    }
                    setConfirming(null);
                    void run(() => gitBranch(sessionId, branch.name, false, true));
                  }}
                >
                  {confirming === `switch:${branch.name}`
                    ? t("Switch? git may run a program of the repository")
                    : t("Switch")}
                </button>
              )}
            </li>
          ))}
        </ul>
        <div className="code-git-actions">
          <input
            className="code-git-input"
            value={branchName}
            aria-label={t("New branch name")}
            placeholder={t("New branch name")}
            onChange={(event) => setBranchName(event.target.value)}
          />
          <button
            type="button"
            className="btn btn-ghost"
            disabled={busy || branchName.trim() === ""}
            onClick={() =>
              void run(async () => {
                await gitBranch(sessionId, branchName, true);
                setBranchName("");
              })
            }
          >
            {t("Create and switch")}
          </button>
        </div>
      </section>

      <section className="code-git-section" aria-label={t("Stash")}>
        <h3 className="code-git-title">{t("Stash")}</h3>
        <ul className="code-git-list">
          {(status?.stashes ?? []).map((stash) => (
            <li key={stash.index} className="code-git-entry">
              <span className="code-git-path">{stash.message}</span>
              <button
                type="button"
                className="btn btn-ghost"
                disabled={busy}
                onClick={() => {
                  const key = `pop:${stash.index}`;
                  if (panel && !panel.sandboxed && confirming !== key) {
                    setConfirming(key);
                    return;
                  }
                  setConfirming(null);
                  void run(() =>
                    gitStash(sessionId, "pop", { index: stash.index, confirmed: true }),
                  );
                }}
              >
                {confirming === `pop:${stash.index}`
                  ? t("Put back? git may run a program of the repository")
                  : t("Put back")}
              </button>
              <button
                type="button"
                className="btn btn-ghost"
                disabled={busy}
                onClick={() => void run(() => gitStash(sessionId, "drop", { index: stash.index }))}
              >
                {t("Drop")}
              </button>
            </li>
          ))}
        </ul>
        <div className="code-git-actions">
          <input
            className="code-git-input"
            value={stashMessage}
            aria-label={t("Stash message")}
            placeholder={t("Stash message")}
            onChange={(event) => setStashMessage(event.target.value)}
          />
          <button
            type="button"
            className="btn btn-ghost"
            disabled={busy || unstaged.length + staged.length === 0}
            onClick={() =>
              void run(async () => {
                await gitStash(sessionId, "push", { message: stashMessage, untracked: true });
                setStashMessage("");
              })
            }
          >
            {t("Set changes aside")}
          </button>
        </div>
      </section>

      <GithubSection sessionId={sessionId} context={panel?.github ?? null} disabled={busy} />
    </div>
  );
}
