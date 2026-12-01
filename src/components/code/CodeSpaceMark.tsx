import { IconCode } from "central-icons/IconCode";
import { t } from "../../lib/i18n";

/**
 * The name of the Code space: its icon and its title, drawn once. The desktop
 * sidebar and the phone's code screens both show this, so the two shells name
 * the space the same way (lot X2, second pass).
 */
export function CodeSpaceMark({ size = 14 }: { size?: number }) {
  return (
    <span className="code-space-mark">
      <IconCode size={size} aria-hidden />
      {t("Code")}
    </span>
  );
}
