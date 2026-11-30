import { IconShareOs } from "central-icons/IconShareOs";
import { useState } from "react";
import { type SharedRun, shareCodeRun } from "../../lib/code/bundle";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";
import "../../styles/code-trust.css";
import { Dialog } from "../ui/Dialog";

/**
 * "Share the run" in the run bar (lot C8.8, ADR-0143): the run as one
 * encrypted bundle, written where the person picks, its key shown once to
 * be given by another channel than the file. No server, no link.
 */
export function ShareRun({ runId }: { runId: string }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button
        type="button"
        className="code-mode-toggle"
        title={t("Share this run as one encrypted file the recipient can replay")}
        onClick={() => setOpen(true)}
      >
        <IconShareOs size={13} aria-hidden />
        {t("Share the run")}
      </button>
      {open ? <ShareRunDialog runId={runId} onClose={() => setOpen(false)} /> : null}
    </>
  );
}

function ShareRunDialog({ runId, onClose }: { runId: string; onClose: () => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [shared, setShared] = useState<SharedRun | null>(null);
  const [copied, setCopied] = useState(false);
  const share = () => {
    setBusy(true);
    setError(null);
    void shareCodeRun(runId)
      .then((result) => {
        if (!result.cancelled) setShared(result);
      })
      .catch((cause) => setError(messageFromError(cause)))
      .finally(() => setBusy(false));
  };
  const copy = (key: string) => {
    void navigator.clipboard
      .writeText(key)
      .then(() => setCopied(true))
      .catch(() => setCopied(false));
  };
  return (
    <Dialog
      open
      onClose={onClose}
      className="code-trust-dialog"
      leading={<IconShareOs size={16} aria-hidden />}
      title={t("Share the run")}
      description={t(
        "The run becomes one encrypted file: its signed journal, the folder as it started, the model's answers, the environment and the expected diff. The recipient replays it with subrosa-code bundle replay. Secret files are left out, and paths and tokens are removed.",
      )}
      footer={
        shared ? (
          <button type="button" className="btn btn-primary" onClick={onClose}>
            {t("Done")}
          </button>
        ) : (
          <>
            <button type="button" className="btn btn-secondary" onClick={onClose}>
              {t("Cancel")}
            </button>
            <button type="button" className="btn btn-primary" disabled={busy} onClick={share}>
              {busy ? t("Making the bundle…") : t("Choose where to save it")}
            </button>
          </>
        )
      }
    >
      <div className="code-trust-body">
        {error ? (
          <p className="code-trust-error" role="alert">
            {error}
          </p>
        ) : null}
        {shared?.key ? (
          <>
            <p className="code-trust-note">
              {t(
                "Saved as {file}. Give the recipient this key by another channel than the file: it is shown only now.",
                {
                  file: shared.fileName ?? "",
                },
              )}
            </p>
            <p className="code-trust-folder">
              <code>{shared.key}</code>
            </p>
            <button
              type="button"
              className="btn btn-secondary"
              onClick={() => copy(shared.key ?? "")}
            >
              {copied ? t("Key copied") : t("Copy the key")}
            </button>
            {shared.signer ? (
              <p className="code-trust-note">
                {t("They also need this device's provenance key, to pass as --signer: {signer}", {
                  signer: shared.signer,
                })}
              </p>
            ) : null}
            {shared.withheld.length > 0 ? (
              <p className="code-trust-note">
                {t("Left out because they hold secrets: {files}", {
                  files: shared.withheld.join(", "),
                })}
              </p>
            ) : null}
            {(shared.notText ?? []).length > 0 ? (
              <p className="code-trust-note">
                {t("Left out because they are not text: {files}", {
                  files: (shared.notText ?? []).join(", "),
                })}
              </p>
            ) : null}
            <p className="code-trust-note">
              {t(
                "{count} files leave in the bundle. A secret's value is refused when it is written as is or in a common encoding, but a run that encrypts or encodes one on purpose another way cannot be detected: check what the run wrote before you send the file.",
                { count: String(shared.carried ?? 0) },
              )}
            </p>
          </>
        ) : (
          <>
            <p className="code-trust-note">
              {t(
                "The recipient's own rules and jail judge every tool again: nothing you approved approves anything for them, and their copy of the folder is not trusted until they say so.",
              )}
            </p>
            <p className="code-trust-note">
              {t(
                "What will differ: the replay runs the code assistant without the app, so the app's own tools (your notes, connectors) are missing there, and each question you approved here is asked of the recipient at their terminal, or refused.",
              )}
            </p>
            <p className="code-trust-note">
              {t(
                "The recipient checks and replays it only on a Mac, inside a jail: on Windows, the bundle can be neither checked nor replayed.",
              )}
            </p>
          </>
        )}
      </div>
    </Dialog>
  );
}
