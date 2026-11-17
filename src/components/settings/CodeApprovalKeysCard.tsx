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
  const [comparing, setComparing] = useState<string | null>(null);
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
    }
  }

  return (
    <div className="settings-card account-card">
      <h3 className="settings-row-title">{t("Code approvals from your phone")}</h3>
      <p className="settings-row-description">
        {t(
          "A phone answers your code runs only with a key you accepted here. Accept a key only if your phone shows exactly the same fingerprint.",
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
            {comparing === key.id ? (
              <p className="settings-row-description">
                {t("Does your phone show exactly {fingerprint}?", {
                  fingerprint: key.fingerprint,
                })}
              </p>
            ) : null}
          </div>
          <div className="code-approval-key-actions">
            {key.acceptedHere ? null : comparing === key.id ? (
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy}
                onClick={() => void run(() => acceptApprovalKey(key.id, key.fingerprint))}
              >
                {t("Yes, accept it")}
              </button>
            ) : (
              <button
                type="button"
                className="btn btn-secondary"
                disabled={busy}
                onClick={() => setComparing(key.id)}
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
