import { IconCode } from "central-icons/IconCode";
import { t } from "../../lib/i18n";

/**
 * The name of the Code space: its icon and its title, drawn once. The desktop
 * sidebar and the phone's code screens both show this, so the two shells name
 * the space the same way (lot X2, second pass).
 */
export function CodeSpaceMark({
  size = 14,
  label,
}: {
  size?: number;
  /** What follows the icon when the screen has a title to keep ("Code runs"). */
  label?: string;
}) {
  return (
    <span className="code-space-mark">
      <IconCode size={size} aria-hidden />
      {label ?? t("Code")}
    </span>
  );
}
