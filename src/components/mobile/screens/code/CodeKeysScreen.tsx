import { useRef, useState } from "react";
import { t } from "../../../../lib/i18n";
import { messageFromError } from "../../../../lib/errors";
import { useModalFocus } from "../../../../lib/modal-focus";
import {
  type ApprovalKey,
  enrollApprovalKey,
  listApprovalKeys,
  revokeApprovalKey,
  useSupervised,
} from "../../../../lib/code/supervision";
import { StackHeader } from "../../StackHeader";

/** The fingerprint in two lines of four groups, so both screens read alike. */
function FingerprintLines({ fingerprint }: { fingerprint: string }) {
  const groups = fingerprint.split("-");
  return (
    <p className="code-phone-fingerprint">
      <span>{groups.slice(0, 4).join(" ")}</span>
      <span>{groups.slice(4).join(" ")}</span>
    </p>
  );
}

/**
 * This phone's approval key and the account's others (lot C6.3, the
 * follow-up of C6.2): set it up, compare its fingerprint with the one your
 * Mac shows and accept it there, and revoke any key you no longer trust.
 */
export function CodeKeysScreen({
  onBack,
  biometric = false,
}: {
  onBack: () => void;
  /** Whether this phone's key asks for Face ID (iOS). */
  biometric?: boolean;
}) {
  const keys = useSupervised<ApprovalKey[]>(listApprovalKeys, []);
  const [name, setName] = useState(biometric ? "iPhone" : t("My phone"));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  // The confirmation takes the keyboard while it is open (spec modal-focus):
  // focus goes to the safe answer, Tab stays, Escape keeps the key, and
  // focus goes back to the button that asked (L132).
  const confirmation = useRef<HTMLElement | null>(null);
  useModalFocus(confirmation, {
    open: confirming !== null,
    onClose: () => setConfirming(null),
    initialFocusSelector: ".code-phone-secondary",
  });
  const live = keys.data.filter((key) => !key.revokedAt);
  const own = live.find((key) => key.here);
  const others = live.filter((key) => !key.here);
  const revoked = keys.data.filter((key) => key.revokedAt);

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
      setConfirming(null);
    }
  }

  return (
    <div className="mobile-screen-root code-phone">
      <StackHeader title={t("Approvals")} onBack={onBack} />
      <div className="mobile-settings-scroll">
        {own ? (
          <section className="code-phone-card" aria-label={t("This phone's key")}>
            <p className="code-phone-card-kicker">{t("This phone's key")}</p>
            <FingerprintLines fingerprint={own.fingerprint} />
            <p className="code-phone-card-text">
              {t(
                "On your Mac, open Settings, then Account: it must show these same 32 characters exactly, and asks you to type four groups of them, counted from 1, left to right, top line first.",
              )}
            </p>
            <p className="code-phone-card-note">
              {t("Device {device}, {protection}", {
                device: own.deviceName || own.deviceId,
                protection:
                  own.declaredProtection === "secure_enclave_biometry"
                    ? t("kept in the Secure Enclave behind Face ID")
                    : t("kept in the keychain behind Face ID"),
              })}
            </p>
            <div className="code-phone-actions">
              <button
                type="button"
                className="code-phone-secondary"
                disabled={busy}
                onClick={() => setConfirming(own.id)}
              >
                {t("Revoke this key")}
              </button>
            </div>
          </section>
        ) : (
          <section className="code-phone-card" aria-label={t("Set up approvals")}>
            <p className="code-phone-card-kicker">{t("Set up approvals")}</p>
            <p className="code-phone-card-text">
              {biometric
                ? t(
                    "This phone makes a key that only Face ID can use. Your Mac answers nothing from it until you accept it there, after comparing its fingerprint.",
                  )
                : t(
                    "This phone makes a key only it can use. Your Mac answers nothing from it until you accept it there, after comparing its fingerprint.",
                  )}
            </p>
            <label className="code-phone-label">
              {t("Name of this phone")}
              <input
                className="code-phone-input"
                value={name}
                maxLength={64}
                onChange={(event) => setName(event.target.value)}
              />
            </label>
            <div className="code-phone-actions">
              <button
                type="button"
                className="code-phone-primary"
                disabled={busy || name.trim().length === 0}
                onClick={() => void run(() => enrollApprovalKey(name.trim()))}
              >
                {biometric ? t("Set up with Face ID") : t("Set up")}
              </button>
            </div>
          </section>
        )}

        {others.length > 0 ? (
          <section className="code-phone-section" aria-label={t("Other keys")}>
            <h2 className="code-phone-section-title">{t("Other keys of your account")}</h2>
            <ul className="code-phone-keys">
              {others.map((key) => (
                <li key={key.id} className="code-phone-key">
                  <span className="code-phone-key-name">{key.deviceName || key.deviceId}</span>
                  <span className="code-phone-key-print">{key.fingerprint}</span>
                  <button
                    type="button"
                    className="code-phone-link"
                    disabled={busy}
                    onClick={() => setConfirming(key.id)}
                  >
                    {t("Revoke")}
                  </button>
                </li>
              ))}
            </ul>
          </section>
        ) : null}

        {confirming ? (
          <section
            ref={confirmation}
            tabIndex={-1}
            className="code-phone-card"
            aria-label={t("Revoke a key")}
          >
            <p className="code-phone-card-text">
              {t(
                "A revoked key signs nothing again, on every device it reaches. This cannot be undone: set up a new key to answer from that phone.",
              )}
            </p>
            <div className="code-phone-actions">
              <button
                type="button"
                className="code-phone-danger"
                disabled={busy}
                onClick={() => void run(() => revokeApprovalKey(confirming))}
              >
                {t("Revoke")}
              </button>
              <button
                type="button"
                className="code-phone-secondary"
                disabled={busy}
                onClick={() => setConfirming(null)}
              >
                {t("Keep it")}
              </button>
            </div>
          </section>
        ) : null}

        {revoked.length > 0 ? (
          <p className="mobile-settings-footnote">
            {t("{count} revoked keys are kept so they can never sign again.", {
              count: revoked.length,
            })}
          </p>
        ) : null}
        {error ? (
          <p
            className="mobile-settings-footnote mobile-settings-result"
            data-ok="false"
            role="alert"
          >
            {error}
          </p>
        ) : null}
      </div>
    </div>
  );
}
