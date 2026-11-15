import { IconBubbleText } from "central-icons/IconBubbleText";
import { IconPullRequest } from "central-icons/IconPullRequest";
import { useCallback, useEffect, useState } from "react";
import { currentChatSeams } from "../../../lib/code/chat-seams";
import {
  type Check,
  commentRequest,
  type GithubAction,
  type GithubAsk,
  type GithubContext,
  type GithubOutcome,
  githubAct,
  type PrComment,
  type PullRequest,
  readChecks,
  readComments,
  readPullRequest,
  readPullRequests,
  TRUSTED_ASSOCIATIONS,
} from "../../../lib/code/git";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";

type Pending = {
  action: GithubAction;
  ask: GithubAsk;
  outcome: Extract<GithubOutcome, { kind: "confirm" }>;
  then: (done: Extract<GithubOutcome, { kind: "done" }>) => void;
};

/**
 * GitHub in the git panel (lot C5.2): the branch's pull request, created,
 * its checks and comments followed, a comment answered or handed to the
 * assistant. Every call goes through the GitHub connector and its rules:
 * when a rule asks (every write, by default), the exact call is shown and
 * runs only once confirmed; Rust checks that what runs is what was shown.
 */
export function GithubSection({
  sessionId,
  context,
  disabled,
}: {
  sessionId: string;
  /** Read with the panel's status. */
  context: GithubContext | null;
  disabled: boolean;
}) {
  const [pr, setPr] = useState<PullRequest | null>(null);
  const [checks, setChecks] = useState<{ state: string | null; checks: Check[] } | null>(null);
  const [comments, setComments] = useState<PrComment[] | null>(null);
  const [pending, setPending] = useState<Pending | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");
  const [base, setBase] = useState("");
  const [reply, setReply] = useState("");

  const ask = useCallback(
    async (
      action: GithubAction,
      request: GithubAsk,
      then: (done: Extract<GithubOutcome, { kind: "done" }>) => void,
      confirmed?: string,
    ) => {
      setBusy(true);
      setError(null);
      try {
        const outcome = await githubAct(sessionId, action, request, confirmed);
        if (outcome.kind === "confirm") setPending({ action, ask: request, outcome, then });
        else {
          setPending(null);
          then(outcome);
        }
      } catch (cause) {
        setPending(null);
        setError(messageFromError(cause));
      } finally {
        setBusy(false);
      }
    },
    [sessionId],
  );

  const follow = useCallback(
    (number: number) => {
      void ask("checks", { number }, (done) => setChecks(readChecks(done.data)));
      void ask("comments", { number }, (done) => setComments(readComments(done.data)));
    },
    [ask],
  );

  // The branch's open pull request, looked up once per branch and remote.
  const ready = context?.connector === "ready" && !!context.repository && !!context.branch;
  const where = ready
    ? `${context?.repository?.owner}/${context?.repository?.name}:${context?.branch}`
    : "";
  const firstBase = context?.base ?? "";
  // biome-ignore lint/correctness/useExhaustiveDependencies: once per branch; ask and follow are stable per chat.
  useEffect(() => {
    if (firstBase) setBase((current) => current || firstBase);
    setPr(null);
    setChecks(null);
    setComments(null);
    if (!where) return;
    void ask("find", {}, (done) => {
      const found = readPullRequests(done.data)[0] ?? null;
      setPr(found);
      if (found) follow(found.number);
    });
  }, [where]);

  if (!context) return null;
  const hold = disabled || busy;
  const handToAssistant = async (comment: PrComment) => {
    if (!pr) return;
    const seams = currentChatSeams();
    if (!seams) {
      setError(t("Open the chat to send your comments."));
      return;
    }
    const text = commentRequest(comment, pr.number);
    // A comment from someone without write access is only drafted: the
    // person reads it in the composer before it goes.
    if (seams.isBusy(sessionId) || !TRUSTED_ASSOCIATIONS.includes(comment.association)) {
      seams.restoreDraft(sessionId, text);
      setNote(t("The comment is in the composer, to send once the assistant is done."));
    } else {
      await seams.send(sessionId, text);
      setNote(t("The comment was sent to the assistant."));
    }
  };

  return (
    <section className="code-git-section" aria-label={t("Pull request")}>
      <h3 className="code-git-title">
        <IconPullRequest size={14} aria-hidden />
        {t("Pull request")}
      </h3>
      {context.connector !== "ready" ? (
        <p className="code-git-muted">
          {context.connector === "off"
            ? t("The GitHub connector is turned off. Turn it on in Settings, under Connectors.")
            : t("Add GitHub in Settings, under Connectors, to work with pull requests here.")}
        </p>
      ) : !context.repository ? (
        <p className="code-git-muted">{t("This repository has no remote on github.com.")}</p>
      ) : (
        <>
          <p className="code-git-muted">
            {context.repository.owner}/{context.repository.name}
            {context.branch ? ` · ${context.branch}` : ""}
          </p>
          {!context.pushed || context.ahead > 0 ? (
            <p className="code-tool-note" data-tone="warning">
              {t(
                "Push this branch with your own git before you open its pull request: Sub Rosa does not push.",
              )}
            </p>
          ) : null}
          {pr ? (
            <div className="code-git-pr">
              <p>
                <strong>#{pr.number}</strong> {pr.title}
                {pr.url ? (
                  <>
                    {" "}
                    <a href={pr.url} target="_blank" rel="noreferrer">
                      {t("Open on GitHub")}
                    </a>
                  </>
                ) : null}
              </p>
              <h4 className="code-git-title">{t("Checks")}</h4>
              {checks ? (
                checks.checks.length > 0 ? (
                  <ul className="code-git-list">
                    {checks.checks.map((check) => (
                      <li key={`${check.name}:${check.state}`} className="code-git-entry">
                        <span className="code-git-path">{check.name}</span>
                        <code className="code-git-letter">{check.state}</code>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className="code-git-muted">{t("No check has reported yet.")}</p>
                )
              ) : null}
              <h4 className="code-git-title">{t("Comments")}</h4>
              <ul className="code-git-list">
                {(comments ?? []).map((comment) => (
                  <li key={comment.id} className="code-git-comment">
                    <p className="code-git-muted">
                      {comment.author} ({comment.association.toLowerCase()})
                    </p>
                    <p>{comment.body}</p>
                    <button
                      type="button"
                      className="btn btn-ghost"
                      disabled={hold}
                      onClick={() => void handToAssistant(comment)}
                    >
                      <IconBubbleText size={14} aria-hidden />
                      {t("Hand to the assistant")}
                    </button>
                  </li>
                ))}
              </ul>
              <textarea
                className="code-git-message"
                rows={2}
                value={reply}
                aria-label={t("Your comment")}
                placeholder={t("Your comment")}
                onChange={(event) => setReply(event.target.value)}
              />
              <div className="code-git-actions">
                <button
                  type="button"
                  className="btn btn-ghost"
                  disabled={hold}
                  onClick={() => follow(pr.number)}
                >
                  {t("Refresh")}
                </button>
                <button
                  type="button"
                  className="btn btn-secondary"
                  disabled={hold || reply.trim() === ""}
                  onClick={() =>
                    void ask("reply", { number: pr.number, body: reply }, () => {
                      setReply("");
                      follow(pr.number);
                    })
                  }
                >
                  {t("Comment")}
                </button>
              </div>
            </div>
          ) : (
            <div className="code-git-pr">
              <input
                className="code-git-input"
                value={title}
                aria-label={t("Pull request title")}
                placeholder={t("Pull request title")}
                onChange={(event) => setTitle(event.target.value)}
              />
              <textarea
                className="code-git-message"
                rows={3}
                value={body}
                aria-label={t("Description")}
                placeholder={t("Description")}
                onChange={(event) => setBody(event.target.value)}
              />
              <div className="code-git-actions">
                <input
                  className="code-git-input"
                  value={base}
                  aria-label={t("Merge into")}
                  placeholder={t("Merge into")}
                  onChange={(event) => setBase(event.target.value)}
                />
                <button
                  type="button"
                  className="btn btn-secondary"
                  disabled={hold || title.trim() === "" || base.trim() === ""}
                  onClick={() =>
                    void ask("create", { title, body, base }, (done) => {
                      const made = readPullRequest(done.data);
                      setPr(made);
                      setNote(t("The pull request is open."));
                      if (made) follow(made.number);
                    })
                  }
                >
                  <IconPullRequest size={14} aria-hidden />
                  {t("Open the pull request")}
                </button>
              </div>
            </div>
          )}
        </>
      )}
      {pending ? (
        <fieldset className="code-git-confirm" aria-label={t("Confirm this GitHub action")}>
          <p>
            {t(
              "Your rules for the GitHub connector ask before {tool}. This is what will be sent:",
              {
                tool: pending.outcome.tool,
              },
            )}
          </p>
          <pre className="code-git-args">{JSON.stringify(pending.outcome.arguments, null, 2)}</pre>
          <div className="code-git-actions">
            <button
              type="button"
              className="btn btn-ghost"
              disabled={busy}
              onClick={() => setPending(null)}
            >
              {t("Cancel")}
            </button>
            <button
              type="button"
              className="btn btn-secondary"
              disabled={busy}
              onClick={() =>
                void ask(pending.action, pending.ask, pending.then, pending.outcome.print)
              }
            >
              {t("Send it")}
            </button>
          </div>
        </fieldset>
      ) : null}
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
    </section>
  );
}
