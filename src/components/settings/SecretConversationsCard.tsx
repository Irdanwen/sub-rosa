import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";

/**
 * Settings › Privacy: the conversations that received the content of a file
 * that may hold secrets (lot C3.5, ADR-0126 addendum of 2026-11-10, D3).
 * While one exists, the agent's requests that name no conversation (a
 * summary, a compression, reading an image) go only to a model in a TEE: the
 * runtime sends them without saying which conversation they serve. This card
 * says so, and lets the person forget them. The values Sub Rosa served stay
 * refused to a model outside a TEE whatever is forgotten.
 */
export function SecretConversationsCard() {
  const [count, setCount] = useState<number | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(() => {
    Promise.resolve()
      .then(() => invoke<number | null>("code_secret_marks"))
      .then((next) => setCount(typeof next === "number" ? next : null))
      // A bridge without the command (a preview page, an older build): quiet.
      .catch(() => setCount(undefined));
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  async function forget() {
    setBusy(true);
    setError(null);
    try {
      const next = await invoke<number | null>("code_secret_marks_forget");
      setCount(typeof next === "number" ? next : null);
    } catch (err) {
      setError(messageFromError(err));
    } finally {
      setBusy(false);
    }
  }

  if (count === undefined || count === 0) return null;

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
              "Forget them to let them, and those requests, use any model again. The values Sub Rosa served from those files stay refused to a model outside a TEE.",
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
