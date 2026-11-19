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
  const outside = provenance.state === "verified_outside_jail";
  const partial = provenance.partial?.includes("app_run") ?? false;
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
      {verified
        ? t("Provenance: verified")
        : outside
          ? t("Provenance: verified outside the jail")
          : t("Provenance: not verified")}
      {partial ? <span>{t("· partial journal")}</span> : null}
      {provenance.receiptsAbsent && provenance.completions > 0 ? (
        <span>{t("· receipts absent")}</span>
      ) : null}
    </button>
  );
}

function titleOf(provenance: Provenance): string {
  const receipts = t(
    "Carpe Diem's TEE attests the inference, not what ran on this device, and it returns no receipt per completion: this device's signature covers the rest.",
  );
  const run = runOf(provenance);
  const partial = provenance.partial?.includes("app_run")
    ? ` ${t("Partial journal: the app's runs do not record their tool calls and completions yet.")}`
    : "";
  if (provenance.state === "verified") {
    return `${t("This run's journal is chained and signed by this device's key.")}${run}${partial} ${receipts}`;
  }
  if (provenance.state === "verified_outside_jail") {
    return `${t("This run's journal is chained and signed, but nothing in it says the run worked in the jail: the agent could reach this device's keys and database, so this device's own trust does not hold for it.")}${run}${partial} ${receipts}`;
  }
  return `${reasonOf(provenance.code)} ${receipts}`;
}

/** The run's model, mode and engine, as its journal records them (escaped
 * by Rust before they reach the page). */
function runOf(provenance: Provenance): string {
  const models = provenance.models?.length ? provenance.models.join(", ") : t("unknown");
  return ` ${t("Model: {models}. Mode: {mode}. Engine: {engine}.", {
    models,
    mode: provenance.mode ?? t("unknown"),
    engine: provenance.engine ?? t("unknown"),
  })}`;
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
    case "incomplete":
      return t("This device lost lines of the journal: it is incomplete.");
    case "opened":
      return t("The commit's note does not open the journal's record of a file it changes.");
    default:
      return t("The journal was changed or cannot be read.");
  }
}
