import { useEffect, useState } from "react";
import { councilCycleForSession } from "../../../lib/council";
import { t } from "../../../lib/i18n";
import { TeamSurface } from "./TeamSurface";

/** The dock's Team tab: finds the mandate of the chat's session, and shows
 * the team of that mandate. */
export default function TeamPanel({ sessionId }: { sessionId: string }) {
  const [mandateId, setMandateId] = useState<string | null | undefined>(undefined);
  useEffect(() => {
    let live = true;
    void councilCycleForSession(sessionId)
      .then((cycle) => live && setMandateId(cycle?.id ?? null))
      .catch(() => live && setMandateId(null));
    return () => {
      live = false;
    };
  }, [sessionId]);
  if (mandateId === undefined) return <p className="team-note">{t("Reading the team.")}</p>;
  if (!mandateId) {
    return (
      <p className="team-note">
        {t("A team starts from a mandate the council issued. This chat has none yet.")}
      </p>
    );
  }
  return <TeamSurface mandateId={mandateId} />;
}
