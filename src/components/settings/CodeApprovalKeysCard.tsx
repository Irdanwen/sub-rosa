import { useState } from "react";
import { t } from "../../lib/i18n";
import { messageFromError } from "../../lib/errors";
import {
  type ApprovalKey,
  acceptApprovalKey,
  listApprovalKeys,
  revokeApprovalKey,
  useSupervised,
} from "../../lib/code/supervision";

/**
 * The desk's gesture that makes a phone's approval key count (lot C6.2,
 * pass 2; its screen, lot C6.3): the key's fingerprint shown large, to be
 * compared with the one the phone shows, then accepted here, or revoked.
 * A key nobody accepted on this Mac signs nothing it reads. Desktop only:
 * a phone accepts nothing.
 */
export function CodeApprovalKeysCard() {
  const keys = useSupervised<ApprovalKey[]>(listApprovalKeys, []);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Lot C6.3, suivi L2 of C6.2: the person types one group of the
  // fingerprint as the PHONE shows it, chosen here at random, rather than
  // comparing two screens by eye.
  const [comparing, setComparing] = useState<{ keyId: string; group: number } | null>(null);
  const [typed, setTyped] = useState("");
  const live = keys.data.filter((key) => !key.revokedAt && !key.here);
  if (keys.loaded && live.length === 0) return null;

  async function run(work: () => Promise<unknown>) {
    setBusy(true);
    setError(null);
    try {
      await work();
      await keys.reload();
    } catch (failure) {
      setError(messageFromError(failure));
    } finally {
      setBusy(false);
      setComparing(null);
      setTyped("");
    }
  }

  const groupOf = (fingerprint: string, group: number) => fingerprint.split("-")[group - 1] ?? "";
  const typedMatches = (fingerprint: string, group: number) =>
    typed.trim().toUpperCase() === groupOf(fingerprint, group) && typed.trim().length === 4;

  return (
    <div className="settings-card account-card">
      <h3 className="settings-row-title">{t("Code approvals from your phone")}</h3>
      <p className="settings-row-description">
        {t(
          "A phone answers your code runs only with a key you accepted here. To accept one, you type a group of the fingerprint your phone shows.",
        )}
      </p>
      {live.map((key) => (
        <div className="account-device code-approval-key" key={key.id}>
          <div>
            <strong>{key.deviceName || key.deviceId}</strong>
            <p className="code-approval-fingerprint">{key.fingerprint}</p>
            <p className="settings-row-description">
              {key.acceptedHere
                ? t("Accepted on this Mac. It can answer your runs.")
                : t("Not accepted: it answers nothing yet.")}{" "}
              {t("Device {device}.", { device: key.deviceId })}
            </p>
            {comparing?.keyId === key.id ? (
              <label className="settings-row-description code-approval-group">
                {t(
                  "On your phone, read group {group} of the fingerprint (counted from 1, left to right, top line first) and type it here.",
                  { group: comparing.group },
                )}
                <input
                  className="code-approval-group-input"
                  value={typed}
                  maxLength={4}
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(event) => setTyped(event.target.value)}
                  aria-label={t("Group {group} as your phone shows it", { group: comparing.group })}
                />
              </label>
            ) : null}
          </div>
          <div className="code-approval-key-actions">
            {key.acceptedHere ? null : comparing?.keyId === key.id ? (
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy || !typedMatches(key.fingerprint, comparing.group)}
                onClick={() => void run(() => acceptApprovalKey(key.id, key.fingerprint))}
              >
                {t("Accept this key")}
              </button>
            ) : (
              <button
                type="button"
                className="btn btn-secondary"
                disabled={busy}
                onClick={() => {
                  setTyped("");
                  setComparing({ keyId: key.id, group: 1 + Math.floor(Math.random() * 8) });
                }}
              >
                {t("Compare and accept")}
              </button>
            )}
            <button
              type="button"
              className="btn btn-secondary"
              disabled={busy}
              onClick={() => void run(() => revokeApprovalKey(key.id))}
            >
              {t("Revoke")}
            </button>
          </div>
        </div>
      ))}
      {error ? (
        <p className="settings-row-description" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}
