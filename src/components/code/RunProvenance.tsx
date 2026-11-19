import { IconShieldCheck } from "central-icons/IconShieldCheck";
import { IconShieldCrossed } from "central-icons/IconShieldCrossed";
import { useCallback, useEffect, useState } from "react";
import { codeRunProvenance, type RunProvenance as Provenance } from "../../lib/code/provenance";
import { t } from "../../lib/i18n";

/**
 * The run's provenance in the run bar (lot C8.2, ADR-0131): verified or
 * not, and that the completions' receipts are absent. Read when the bar
 * mounts and again on a click, never on a timer.
 */
export function RunProvenance({ sessionId }: { sessionId: string }) {
  const [provenance, setProvenance] = useState<Provenance | null>(null);
  const load = useCallback(() => {
    codeRunProvenance(sessionId)
      .then(setProvenance)
      .catch(() => setProvenance(null));
  }, [sessionId]);
  useEffect(load, [load]);

  if (!provenance || provenance.state === "none") return null;
  const verified = provenance.state === "verified";
  return (
    <button
      type="button"
      className="code-mode-toggle"
      data-provenance={provenance.state}
      title={titleOf(provenance)}
      onClick={load}
    >
      {verified ? (
        <IconShieldCheck size={13} aria-hidden />
      ) : (
        <IconShieldCrossed size={13} aria-hidden />
      )}
      {verified ? t("Provenance: verified") : t("Provenance: not verified")}
      {provenance.receiptsAbsent ? <span>{t("· receipts absent")}</span> : null}
    </button>
  );
}

function titleOf(provenance: Provenance): string {
  const receipts = t(
    "Carpe Diem's TEE attests the inference, not what ran on this device, and it returns no receipt per completion: this device's signature covers the rest.",
  );
  if (provenance.state === "verified") {
    return `${t("This run's journal is chained and signed by this device's key.")} ${receipts}`;
  }
  return `${reasonOf(provenance.code)} ${receipts}`;
}

function reasonOf(code: string | null | undefined): string {
  switch (code) {
    case "unsigned":
      return t("Not signed yet: the journal is signed when the run ends and at each commit.");
    case "untrusted_key":
      return t("Signed by a key this device does not list.");
    case "diff_not_compared":
      return t("The commit's diff could not be compared with the journal.");
    case "undeclared_change":
      return t("The commit holds a change the journal does not declare.");
    default:
      return t("The journal was changed or cannot be read.");
  }
}
