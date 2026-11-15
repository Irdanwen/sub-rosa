import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";

/**
 * Settings › Privacy: the conversations that received the content of a file
 * that may hold secrets (lot C3.5, ADR-0126 addendum of 2026-11-10, D3).
 * While one exists, the agent's requests that name no conversation (a
 * summary, a compression, reading an image) go only to a model in a TEE: the
 * runtime sends them without saying which conversation they serve. The values
 * Sub Rosa served from secret files are refused to such a model in any
 * request (D1). This card says so, and lets the person forget both; copies
 * already written may then be sent (sixth pass, D1d).
 */

type SecretMarks = { conversations: number | null; values: boolean };
export function SecretConversationsCard() {
  const [marks, setMarks] = useState<SecretMarks | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(() => {
    Promise.resolve()
      .then(() => invoke<SecretMarks>("code_secret_marks"))
      .then((next) => setMarks(next && typeof next === "object" ? next : undefined))
      // A bridge without the command (a preview page, an older build): quiet.
      .catch(() => setMarks(undefined));
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  async function forget() {
    setBusy(true);
    setError(null);
    try {
      setMarks(await invoke<SecretMarks>("code_secret_marks_forget"));
    } catch (err) {
      setError(messageFromError(err));
    } finally {
      setBusy(false);
    }
  }

  if (marks === undefined) return null;
  const count = typeof marks.conversations === "number" ? marks.conversations : null;
  if (count === 0 && marks.values !== true) return null;

  return (
    <div className="settings-card">
      <div className="settings-row">
        <div className="settings-row-text">
          <h3 className="settings-row-title">{t("Conversations that received a secret file")}</h3>
          <p className="settings-row-description">
            {count === null
              ? t(
                  "Sub Rosa cannot read which conversations received a file that may hold secrets, so every request of the agent goes only to a model that runs in a TEE.",
                )
              : t(
                  "{count} conversations received the content of a file that may hold secrets. While one of them exists, they and the agent's summaries, compressions and image reading go only to a model that runs in a TEE.",
                  { count },
                )}
          </p>
          <p className="settings-row-description">
            {t(
              "Sub Rosa also refuses, to a model outside a TEE, any request that carries a value it served from a secret file. Forgetting them lets the agent's summaries, compressions and image reading, and conversations that only repeat a value, go to any model again. A conversation that read a secret file still holds it, so it keeps going only to a model in a TEE: start a new conversation to leave it.",
            )}
          </p>
          {error ? <p className="settings-row-description">{error}</p> : null}
        </div>
        {count !== null ? (
          <div className="settings-row-control">
            <button
              type="button"
              className="btn btn-secondary"
              disabled={busy}
              onClick={() => void forget()}
            >
              {t("Forget them")}
            </button>
          </div>
        ) : null}
      </div>
    </div>
  );
}
