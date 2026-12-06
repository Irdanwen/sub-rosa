import { IconLayoutTopbar } from "central-icons/IconLayoutTopbar";
import { useMemo } from "react";
import { t } from "../../lib/i18n";
import { isMobilePlatform } from "../../lib/mobile";
import { useWordProcessor } from "../../lib/note-word-processor";

/**
 * Word processor mode: a fixed formatting bar across the top of every note.
 * The note's header carries the switch, next to reading mode, because both
 * change how the page is worked rather than what it holds. Desktop only: a
 * phone writes with its docked bar.
 */
export function WordProcessorToggle({ reading }: { reading: boolean }) {
  const [on, setOn] = useWordProcessor();
  const mobile = useMemo(() => isMobilePlatform(), []);
  if (mobile) return null;
  const label = on ? t("Hide the formatting bar") : t("Show the formatting bar");
  return (
    <button
      type="button"
      className="note-header-actions ghost-icon-button"
      data-active={on || undefined}
      aria-pressed={on}
      aria-label={label}
      title={reading ? t("The formatting bar shows while you write") : label}
      onClick={() => setOn(!on)}
    >
      <IconLayoutTopbar aria-hidden="true" />
    </button>
  );
}
