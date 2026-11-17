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

/** How many groups of the fingerprint the person types: four of eight,
 * 64 bits, drawn here at random (security review of C6.3: one group was
 * 16 bits, within reach of a key made to share it). */
export const GROUPS_TO_TYPE = 4;

/** `count` distinct group numbers (1 to 8), drawn by the platform's secure
 * random source, in order. */
export function pickGroups(count = GROUPS_TO_TYPE): number[] {
  const chosen = new Set<number>();
  const byte = new Uint8Array(1);
  for (let tries = 0; chosen.size < count && tries < 1000; tries++) {
    crypto.getRandomValues(byte);
    chosen.add((byte[0] % 8) + 1);
  }
  return [...chosen].sort((a, b) => a - b);
}

/** Whether every group asked for was typed as the fingerprint has it. */
export function groupsMatch(
  fingerprint: string,
  groups: number[],
  typed: Record<number, string>,
): boolean {
  const parts = fingerprint.split("-");
  return (
    parts.length === 8 &&
    groups.length >= GROUPS_TO_TYPE &&
    groups.every((group) => (typed[group] ?? "").trim().toUpperCase() === parts[group - 1])
  );
}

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
  // Lot C6.3, suivi L2 of C6.2: the person types four groups of the
  // fingerprint as the PHONE shows them, chosen here at random, rather than
  // comparing two screens by eye.
  const [comparing, setComparing] = useState<{ keyId: string; groups: number[] } | null>(null);
  const [typed, setTyped] = useState<Record<number, string>>({});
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
      setTyped({});
    }
  }

  return (
    <div className="settings-card account-card">
      <h3 className="settings-row-title">{t("Code approvals from your phone")}</h3>
      <p className="settings-row-description">
        {t(
          "A phone answers your code runs only with a key you accepted here. Its whole fingerprint must match the one your phone shows exactly; to accept it, you type four of its groups as the phone shows them.",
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
              <div className="code-approval-group">
                <p className="settings-row-description">
                  {t(
                    "On your phone, read these groups of the fingerprint (counted from 1, left to right, top line first) and type them here.",
                  )}
                </p>
                {comparing.groups.map((group) => (
                  <label key={group} className="settings-row-description">
                    {t("Group {group}", { group })}
                    <input
                      className="code-approval-group-input"
                      value={typed[group] ?? ""}
                      maxLength={4}
                      autoComplete="off"
                      spellCheck={false}
                      onChange={(event) =>
                        setTyped((current) => ({ ...current, [group]: event.target.value }))
                      }
                      aria-label={t("Group {group} as your phone shows it", { group })}
                    />
                  </label>
                ))}
              </div>
            ) : null}
          </div>
          <div className="code-approval-key-actions">
            {key.acceptedHere ? null : comparing?.keyId === key.id ? (
              <button
                type="button"
                className="btn btn-primary"
                disabled={busy || !groupsMatch(key.fingerprint, comparing.groups, typed)}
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
                  setTyped({});
                  setComparing({ keyId: key.id, groups: pickGroups() });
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
