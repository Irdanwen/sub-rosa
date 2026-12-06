import { t } from "../../lib/i18n";
import { useId } from "react";
import { ROSE_MARK_SMALL_PATH } from "./roseMark";

/**
 * The Sub Rosa wordmark: the squircle mark + "Sub Rosa" in the brand serif,
 * inlined so it follows the live theme. The lettering paints in `currentColor`
 * (set by the caller per light/dark) and the mark's squircle gradient derives
 * from --brand, so picking a new accent recolors the logo everywhere it renders
 * (sidebar header, etc.). Scales to the caller's height with width:auto.
 *
 * Drawn at its intended size, the tile is 22 px and the word 19 px: one unit
 * of the viewBox is one CSS pixel at a height of 22. `markOnly` drops the
 * word, for the collapsed rail.
 *
 * (Component name kept as `JuneWordmark` — a technical identifier imported in
 * several places — while the rendered brand is Sub Rosa.)
 */
export function JuneWordmark({
  className,
  markOnly = false,
}: {
  className?: string;
  markOnly?: boolean;
}) {
  const gradientId = `subrosa-wordmark-${useId().replace(/:/g, "")}`;
  // The word's room: 72 units in the brand serif at 19, with slack for a
  // fallback face while the font loads.
  const width = markOnly ? 22 : 112;
  return (
    <svg
      className={className}
      width={width}
      height="22"
      viewBox={`0 0 ${width} 22`}
      fill="none"
      role="img"
      aria-label={t("Sub Rosa")}
    >
      {/* Squircle mark — gradient derives from the selected accent; the rose
          fills 62% of the tile, the app icon's proportion. Under 28 px the
          rose is the six-petal cut. */}
      <rect width="22" height="22" rx="5" fill={`url(#${gradientId})`} />
      <path fill="white" transform="translate(4.18 4.18) scale(0.5683)" d={ROSE_MARK_SMALL_PATH} />
      {markOnly ? null : (
        // "Sub Rosa" in the brand serif; its capitals centred on the tile.
        <text
          x="29"
          y="17"
          fill="currentColor"
          fontSize="19"
          style={{ fontFamily: "var(--font-serif)", fontWeight: 500 }}
        >
          {t("Sub Rosa")}
        </text>
      )}
      <defs>
        <linearGradient
          id={gradientId}
          x1="11"
          y1="0"
          x2="11"
          y2="22"
          gradientUnits="userSpaceOnUse"
        >
          <stop style={{ stopColor: "color-mix(in oklch, var(--brand) 55%, white)" }} />
          <stop offset="1" style={{ stopColor: "var(--brand)" }} />
        </linearGradient>
      </defs>
    </svg>
  );
}
