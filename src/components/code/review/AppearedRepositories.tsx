import { IconCheckmark1Small } from "central-icons/IconCheckmark1Small";
import { useState } from "react";
import { type AppearedRepository, keepRepository } from "../../../lib/code-mode";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";

/**
 * Git repositories that appeared in the project during the run (audit P2,
 * counter-verification): found by their content, whatever path they took
 * in, at the highest risk, before any file. Git runs what a repository's
 * configuration names when the person uses git in it, so keeping one asks
 * once more; until each is reviewed, the person's terminal stays closed.
 */
export function AppearedRepositories({
  sessionId,
  paths,
  unchecked,
  onKept,
}: {
  sessionId: string;
  paths: AppearedRepository[];
  unchecked: boolean;
  onKept: () => void;
}) {
  const [confirming, setConfirming] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  if (paths.length === 0 && !unchecked) return null;
  const keep = (found: AppearedRepository) => {
    const path = found.path;
    if (busy) return;
    if (confirming !== path) {
      setConfirming(path);
      return;
    }
    setBusy(path);
    setError(null);
    void keepRepository(sessionId, found)
      .then(() => {
        setConfirming(null);
        onKept();
      })
      .catch((cause) => setError(messageFromError(cause)))
      .finally(() => setBusy(null));
  };
  return (
    <section
      className="code-review-repos"
      data-risk="high"
      aria-label={t("Git repositories that appeared")}
    >
      <p className="code-review-repos-title">
        {unchecked
          ? t(
              "The project could not be checked for git repositories that appeared during the run. Your terminal stays closed until it can be.",
            )
          : t(
              "A git repository appeared in your project during the run. Git runs what its settings name when you use git in it: look at it before you run any git command there, or delete it.",
            )}
      </p>
      {unchecked ? null : (
        <p className="code-review-note">
          {t(
            "Sub Rosa's terminal and its own git never run what such a repository's settings name. Outside Sub Rosa, only your own git settings protect you, for example safe.bareRepository set to explicit: look at it before you use git on this project in another app.",
          )}
        </p>
      )}
      {error ? (
        <p className="code-review-error" role="alert">
          {error}
        </p>
      ) : null}
      <ul className="code-review-repos-list">
        {paths.map((found) => (
          <li key={found.path}>
            <span className="code-review-path">{found.path}</span>
            <button
              type="button"
              className="btn btn-ghost code-review-revert"
              disabled={busy !== null}
              data-confirming={confirming === found.path ? "true" : undefined}
              onClick={() => keep(found)}
            >
              <IconCheckmark1Small size={14} aria-hidden />
              {confirming === found.path ? t("Keep it: I checked what it runs") : t("Keep it")}
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
