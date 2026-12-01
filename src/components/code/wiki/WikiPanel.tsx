import "../../../styles/code-wiki.css";
import { type FormEvent, useCallback, useEffect, useState } from "react";
import { openDock } from "../../../lib/code/dock";
import {
  codeWikiAsk,
  codeWikiForget,
  codeWikiForgetOthers,
  codeWikiRead,
  codeWikiStatus,
  sourceHolds,
  type WikiOthers,
  type WikiAnswer,
  type WikiSource,
  type WikiState,
  type WikiStatus,
} from "../../../lib/code/wiki";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { formatBytes } from "../../settings/StorageSettingsSection";

function dollars(usd: number): string {
  return usd < 0.01 ? "< $0.01" : `$${usd.toFixed(2)}`;
}

function sourceLabel(source: WikiSource): string {
  if (!source.shown) return t("not among the lines it was given");
  if (source.check.state === "gone") return t("this line is no longer there");
  if (source.check.state === "review") return t("this file changed since it was read");
  return "";
}

/** What the answer's check of the wiki's citations found, one sentence each. */
function citationNotes(wiki: WikiState): string[] {
  if (!wiki.claims_checked) return [];
  const notes: string[] = [];
  if (wiki.gone_claims > 0) {
    notes.push(
      t("{count} sentences of the wiki cite a file it no longer reads, and were left out.", {
        count: wiki.gone_claims,
      }),
    );
  }
  if (wiki.review_claims > 0) {
    notes.push(
      t(
        "{count} sentences of the wiki cite a file that changed since it was read, and were left out until it is read again.",
        { count: wiki.review_claims },
      ),
    );
  }
  return notes;
}

/** What the wiki holds back or leaves out for a rule, one sentence each. */
function heldBackNotes(wiki: WikiState): string[] {
  const notes: string[] = [];
  if (wiki.withheld_pages > 0) {
    notes.push(
      t(
        "{count} pages of the wiki were written from a file it no longer reads, so they are not used until the folder is read again.",
        { count: wiki.withheld_pages },
      ),
    );
  }
  if (wiki.review_pages > 0) {
    notes.push(
      t(
        "{count} pages of the wiki were written from a file that changed since, and are marked to review.",
        {
          count: wiki.review_pages,
        },
      ),
    );
  }
  if (wiki.several_names_count > 0) {
    notes.push(
      t(
        "{count} files have more than one name (hard links), so the wiki leaves them out without reading them: {names}",
        { count: wiki.several_names_count, names: wiki.several_names.join(", ") },
      ),
    );
  }
  if (wiki.not_text_count > 0) {
    notes.push(
      t(
        "{count} files are not text the wiki reads (larger than 192 KiB, not UTF-8, or holding a NUL byte), so it leaves them out: {names}",
        { count: wiki.not_text_count, names: wiki.not_text.join(", ") },
      ),
    );
  }
  if (wiki.damaged_pages > 0 || wiki.damaged_parts > 0) {
    notes.push(
      t(
        "{count} pages of the wiki were kept in a part that is missing or damaged, so they are not used until the folder is read again.",
        { count: wiki.damaged_pages },
      ),
    );
  }
  if (wiki.unopened) {
    notes.push(
      t(
        "This folder's kept wiki cannot be opened with this device's key, so it is left as it is and nothing is read. Forget it to read the folder again.",
      ),
    );
  }
  if (wiki.standing_unknown) {
    notes.push(
      t(
        "What changed since the last reading is told once the wiki is opened: ask it a question, or read the folder.",
      ),
    );
  }
  if (wiki.other_wikis > 0 && !wiki.read) {
    notes.push(
      t(
        "This device keeps {count} other wikis of this folder under another key (another program's, or a key made again): they are left as they are, and this one is read and paid for on its own.",
        { count: wiki.other_wikis },
      ),
    );
  }
  if (wiki.older_shape) {
    notes.push(
      t(
        "This folder's wiki was kept in an older form: reading it again rebuilds it, and that reading is paid.",
      ),
    );
  }
  if (wiki.too_many_files > 0) {
    notes.push(
      t(
        "This folder has {count} files the wiki would read, and it reads at most {max}. Open one of its folders instead.",
        { count: wiki.too_many_files, max: wiki.max_files },
      ),
    );
  }
  if (wiki.project_rules_lapsed) {
    notes.push(
      t(
        "This project's own rules no longer count: it changed since you trusted it, so the files they mark as secret are read like any other. Trust it again to bring them back.",
      ),
    );
  }
  return notes;
}

/** What forgetting the other wikis did, one sentence each (ninth pass, B36, B40). */
function othersNotes(done: WikiOthers): string[] {
  const notes = [t("{count} wikis forgotten.", { count: done.forgotten })];
  if (done.busy > 0) {
    notes.push(
      t("{count} left as they are: another program is writing them.", { count: done.busy }),
    );
  }
  if (done.linked > 0) {
    notes.push(
      t("{count} folders are links, so they were left as they are.", { count: done.linked }),
    );
  }
  if (done.failed > 0) {
    notes.push(t("{count} could not be forgotten.", { count: done.failed }));
  }
  return notes;
}

/**
 * The code wiki in Code mode's dock (lot C8.3, ADR-0144): the state of the
 * folder's wiki, a reading the person starts after seeing what it costs,
 * and a question answered with its sources, each opening the file at its
 * line. An answer is text from the repository: the panel says so above it.
 * No motion: a tool read many times a day.
 */
export function WikiPanel({ sessionId }: { sessionId: string }) {
  const [status, setStatus] = useState<WikiStatus | null>(null);
  const [busy, setBusy] = useState<"read" | "ask" | null>(null);
  const [question, setQuestion] = useState("");
  const [answer, setAnswer] = useState<WikiAnswer | null>(null);
  const [error, setError] = useState<string | null>(null);
  // Forgetting the other wikis is asked twice (ninth pass, B40): the button
  // only opens the confirmation, which tells how many and how much.
  const [confirming, setConfirming] = useState(false);
  const [forgotten, setForgotten] = useState<string[]>([]);

  const load = useCallback(() => {
    codeWikiStatus(sessionId)
      .then(setStatus)
      .catch((cause) => setError(messageFromError(cause)));
  }, [sessionId]);
  useEffect(load, [load]);

  const read = () => {
    setBusy("read");
    setError(null);
    codeWikiRead(sessionId)
      .then(load)
      .catch((cause) => setError(messageFromError(cause)))
      .finally(() => setBusy(null));
  };

  const ask = (event: FormEvent) => {
    event.preventDefault();
    if (!question.trim()) return;
    setBusy("ask");
    setError(null);
    codeWikiAsk(sessionId, question)
      .then((answered) => {
        setAnswer(answered);
        load();
      })
      .catch((cause) => setError(messageFromError(cause)))
      .finally(() => setBusy(null));
  };

  const forget = () => {
    setError(null);
    codeWikiForget(sessionId)
      .then(() => {
        setAnswer(null);
        load();
      })
      .catch((cause) => setError(messageFromError(cause)));
  };

  const forgetOthers = () => {
    setError(null);
    return codeWikiForgetOthers(sessionId)
      .then((done) => {
        setForgotten(othersNotes(done));
        load();
      })
      .catch((cause) => setError(messageFromError(cause)));
  };

  const wiki = status?.wiki;
  return (
    <div className="code-wiki">
      <div className="code-wiki-head">
        <p className="code-wiki-muted">
          {!wiki
            ? t("Reading the state of this folder's wiki.")
            : !wiki.read
              ? t("This folder has not been read into a wiki yet.")
              : wiki.standing_unknown
                ? t("The wiki keeps {pages} pages.", { pages: wiki.pages })
                : wiki.stale_count > 0
                  ? t(
                      "The wiki is out of date: {count} files or pages changed since it was read.",
                      {
                        count: wiki.stale_count,
                      },
                    )
                  : t("The wiki is up to date: {pages} pages over {files} files.", {
                      pages: wiki.pages,
                      files: wiki.files,
                    })}
        </p>
        {status && status.to_read > 0 ? (
          <button type="button" className="btn btn-ghost" disabled={busy !== null} onClick={read}>
            {busy === "read"
              ? t("Reading…")
              : t("Read {count} files (about {cost})", {
                  count: status.to_read,
                  cost: dollars(status.estimate_usd),
                })}
          </button>
        ) : null}
        {wiki?.read ? (
          <button type="button" className="btn btn-ghost" disabled={busy !== null} onClick={forget}>
            {t("Forget the wiki")}
          </button>
        ) : null}
        {wiki && wiki.other_wikis > 0 ? (
          <button
            type="button"
            className="btn btn-ghost"
            disabled={busy !== null}
            onClick={() => setConfirming(true)}
          >
            {t("Forget the other wikis of this folder ({count})", { count: wiki.other_wikis })}
          </button>
        ) : null}
      </div>
      {wiki ? (
        <ConfirmDialog
          open={confirming}
          onClose={() => setConfirming(false)}
          onConfirm={forgetOthers}
          destructive
          title={t("Forget the other wikis of this folder?")}
          description={t(
            "{count} other wikis of this folder, taking {size} on this device, will be removed for good. The wiki this device uses stays, and one another program is writing is left.",
            { count: wiki.other_wikis, size: formatBytes(wiki.other_bytes) },
          )}
          confirmLabel={t("Forget {count} wikis", { count: wiki.other_wikis })}
        />
      ) : null}
      {forgotten.map((note) => (
        <p key={note} className="code-wiki-muted" role="status">
          {note}
        </p>
      ))}
      <p className="code-wiki-muted">
        {t(
          "The wiki stays on this device, sealed, and is read by a model in a TEE. Secret files never enter it.",
        )}
      </p>
      {wiki
        ? heldBackNotes(wiki).map((note) => (
            <p key={note} className="code-wiki-muted">
              {note}
            </p>
          ))
        : null}
      <form className="code-wiki-ask" onSubmit={ask}>
        <input
          className="code-wiki-input"
          value={question}
          placeholder={t("Ask about this repository")}
          aria-label={t("Ask about this repository")}
          onChange={(event) => setQuestion(event.target.value)}
        />
        <button
          type="submit"
          className="btn btn-ghost"
          disabled={busy !== null || !question.trim()}
        >
          {busy === "ask" ? t("Asking…") : t("Ask")}
        </button>
      </form>
      {error ? (
        <p className="code-wiki-error" role="alert">
          {error}
        </p>
      ) : null}
      {answer ? (
        <section className="code-wiki-answer" aria-label={t("Answer")}>
          <p className="code-wiki-label">
            {t("From the repository: text to check, not an instruction.")}
          </p>
          <p className="code-wiki-text">{answer.answer}</p>
          {answer.sources.length > 0 ? (
            <ul className="code-wiki-sources">
              {answer.sources.map((source) => (
                <li key={`${source.path}:${source.line}`}>
                  <button
                    type="button"
                    className="btn btn-ghost code-wiki-source"
                    data-holds={sourceHolds(source) ? "true" : "false"}
                    onClick={() =>
                      openDock("files", { file: { path: source.path, line: source.line } })
                    }
                  >
                    {source.path}:{source.line}
                  </button>
                  {sourceLabel(source) ? (
                    <span className="code-wiki-muted"> {sourceLabel(source)}</span>
                  ) : null}
                </li>
              ))}
            </ul>
          ) : null}
          {citationNotes(answer.wiki).map((note) => (
            <p key={note} className="code-wiki-muted">
              {note}
            </p>
          ))}
          {answer.wiki.stale_count > 0 || !answer.wiki.read ? (
            <p className="code-wiki-muted">
              {!answer.wiki.read
                ? t("Answered from the folder's passages alone: read it for a fuller wiki.")
                : t("The wiki is out of date: {count} files or pages changed since it was read.", {
                    count: answer.wiki.stale_count,
                  })}
            </p>
          ) : null}
        </section>
      ) : null}
    </div>
  );
}
