import { IconShieldCrossed } from "central-icons/IconShieldCrossed";
import { t } from "../../lib/i18n";
import { HoverTip } from "../ui/HoverTip";

/** The session bar's badge for a session that runs without the file
 * sandbox (moved out of AgentWorkspace for the file-size ratchet). */
export function UnrestrictedBadge() {
  const description = t(
    "This session runs without the file sandbox: Sub Rosa can change any file your account can. Sandboxed sessions keep their jail and run alongside on a separate, jailed runtime.",
  );
  return (
    <HoverTip
      tip={description}
      className="agent-safety-badge agent-sandbox-badge"
      tabIndex={0}
      aria-label={t("Unrestricted - {description}", { description: description })}
    >
      <IconShieldCrossed size={13} aria-hidden />
      {t("Unrestricted")}
    </HoverTip>
  );
}
