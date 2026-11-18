import { useRef, useState } from "react";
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
 * random source, in order: the eight groups ranked by a random 32-bit draw
 * each, the first `count` kept. */
export function pickGroups(count = GROUPS_TO_TYPE): number[] {
  const draws = new Uint32Array(8);
  crypto.getRandomValues(draws);
  return [1, 2, 3, 4, 5, 6, 7, 8]
    .map((group) => ({ group, draw: draws[group - 1] }))
    .sort((a, b) => a.draw - b.draw || a.group - b.group)
    .slice(0, count)
    .map(({ group }) => group)
    .sort((a, b) => a - b);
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

/** The fingerprint as the desk shows a key not accepted yet: the groups
 * the person must type are blanked where they stand, so they can only be
 * read on the phone (pass 2 of C6.3, M4); the others stay in view. */
export function maskedFingerprint(fingerprint: string, groups: number[]): string {
  return fingerprint
    .split("-")
    .map((part, index) => (groups.includes(index + 1) ? "····" : part))
    .join("-");
}

/**
 * The desk's gesture that makes a phone's approval key count (lot C6.2,
 * pass 2; its screen, lot C6.3): the key's fingerprint shown with four of
 * its groups blanked, to be typed as the PHONE shows them, then accepted
 * here, or revoked. A key nobody accepted on this Mac signs nothing it
 * reads. Desktop only: a phone accepts nothing.
 */
export function CodeApprovalKeysCard() {
  const keys = useSupervised<ApprovalKey[]>(listApprovalKeys, []);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The groups asked of each key, drawn once by the secure random source;
  // what was typed for each.
  const asked = useRef(new Map<string, number[]>());
  const [typed, setTyped] = useState<Record<string, Record<number, string>>>({});
  const live = keys.data.filter((key) => !key.revokedAt && !key.here);
  if (keys.loaded && live.length === 0) return null;

  const groupsOf = (keyId: string) => {
    let groups = asked.current.get(keyId);
    if (!groups) {
      groups = pickGroups();
      asked.current.set(keyId, groups);
    }
    return groups;
  };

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
    }
  }

  return (
    <div className="settings-card account-card">
      <h3 className="settings-row-title">{t("Code approvals from your phone")}</h3>
      <p className="settings-row-description">
        {t(
          "A phone answers your code runs only with a key you accepted here. Four groups of its fingerprint are hidden on this Mac: type them as your phone shows them, and its fingerprint must match the phone's exactly.",
        )}
      </p>
      {live.map((key) => {
        const groups = key.acceptedHere ? [] : groupsOf(key.id);
        const mine = typed[key.id] ?? {};
        return (
          <div className="account-device code-approval-key" key={key.id}>
            <div>
              <strong>{key.deviceName || key.deviceId}</strong>
              <p className="code-approval-fingerprint">
                {key.acceptedHere ? key.fingerprint : maskedFingerprint(key.fingerprint, groups)}
              </p>
              <p className="settings-row-description">
                {key.acceptedHere
                  ? t("Accepted on this Mac. It can answer your runs.")
                  : t("Not accepted: it answers nothing yet.")}{" "}
                {t("Device {device}.", { device: key.deviceId })}
              </p>
              {key.acceptedHere ? null : (
                <div className="code-approval-group">
                  <p className="settings-row-description">
                    {t(
                      "On your phone, read these groups of the fingerprint (counted from 1, left to right, top line first) and type them here.",
                    )}
                  </p>
                  {groups.map((group) => (
                    <label key={group} className="settings-row-description">
                      {t("Group {group}", { group })}
                      <input
                        className="code-approval-group-input"
                        value={mine[group] ?? ""}
                        maxLength={4}
                        autoComplete="off"
                        spellCheck={false}
                        onChange={(event) =>
                          setTyped((current) => ({
                            ...current,
                            [key.id]: { ...(current[key.id] ?? {}), [group]: event.target.value },
                          }))
                        }
                        aria-label={t("Group {group} as your phone shows it", { group })}
                      />
                    </label>
                  ))}
                </div>
              )}
            </div>
            <div className="code-approval-key-actions">
              {key.acceptedHere ? null : (
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={busy || !groupsMatch(key.fingerprint, groups, mine)}
                  onClick={() => void run(() => acceptApprovalKey(key.id, key.fingerprint))}
                >
                  {t("Accept this key")}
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
        );
      })}
      {error ? (
        <p className="settings-row-description" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}
