import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";
import {
  COUNCIL_EVENT,
  councilVerdicts,
  type CouncilVerdict,
  type CriterionStatus,
} from "../../../lib/council";
import { t } from "../../../lib/i18n";
import { UntrustedText } from "./UntrustedText";

function statusLabel(status: CriterionStatus): string {
  if (status === "satisfied") return t("Held");
  if (status === "unsatisfied") return t("Not held");
  return t("Cannot be verified");
}

function findingLabel(kind: "collateral" | "skipped" | "letter"): string {
  if (kind === "collateral") return t("Done without being asked");
  if (kind === "skipped") return t("Asked for and not done");
  return t("Held in appearance only");
}

/**
 * The verdict, criterion by criterion, each with its proof, and what was
 * done outside the criteria (plan section 8). It reads the council's
 * verdict rows as the council wrote them: every sentence is a model's, so
 * every one is shown as text. A criterion with no proof is never shown as
 * held (the desktop already downgrades it; the surface does not upgrade it).
 */
export function TeamVerdict({ mandateId }: { mandateId: string }) {
  const [verdict, setVerdict] = useState<CouncilVerdict | null>(null);
  const read = useCallback(() => {
    void councilVerdicts(mandateId)
      .then((rows) => setVerdict([...rows].reverse().find((row) => row.status === "ready") ?? null))
      .catch(() => setVerdict(null));
  }, [mandateId]);
  useEffect(() => {
    read();
    const off = listen(COUNCIL_EVENT, read);
    return () => {
      void off.then((stop) => stop());
    };
  }, [read]);
  if (!verdict) return null;
  return (
    <section className="team-verdict" aria-label={t("Verdict")}>
      <h3 className="team-heading">{t("Verdict")}</h3>
      <ul className="team-criteria">
        {verdict.criteria.map((criterion) => (
          <li key={`${criterion.seat}-${criterion.statement}`} data-status={criterion.status}>
            <span className="team-criterion-status">{statusLabel(criterion.status)}</span>
            <UntrustedText text={criterion.statement} />
            <p className="team-proof-label">{t("Proof")}</p>
            {criterion.evidence ? (
              <UntrustedText text={criterion.evidence} className="team-proof" />
            ) : (
              <p className="team-note">{t("No proof was given.")}</p>
            )}
          </li>
        ))}
        {verdict.findings.map((finding) => (
          <li key={`${finding.kind}-${finding.summary}`} data-status="outside">
            <span className="team-criterion-status">{findingLabel(finding.kind)}</span>
            <UntrustedText text={finding.summary} />
            {finding.evidence ? (
              <UntrustedText text={finding.evidence} className="team-proof" />
            ) : null}
          </li>
        ))}
      </ul>
    </section>
  );
}
