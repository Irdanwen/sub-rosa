// "Start from a template" (ADR-0170): every shipped workflow template and
// every composer recipe as a card with its cover. A template opens copied in
// Apps, a recipe opens Compose on that recipe.

import { useId, useMemo, useState } from "react";
import { t } from "../../../lib/i18n";
import { requestComposeRecipe } from "../../../lib/studio/compose/jobs";
import { requestUseTemplate } from "../../../lib/studio/workflow/open";
import {
  filterHomeEntries,
  type HomeEntry,
  type HomeFilter,
  homeEntries,
  homeFilterLabel,
} from "./home-entries";

const FILTERS: HomeFilter[] = ["all", "image", "video", "audio"];

export function openHomeEntry(entry: HomeEntry): void {
  if (entry.source === "template") requestUseTemplate(entry.id);
  else requestComposeRecipe(entry.id);
}

export function HomeMosaic({
  entries: offered,
  onOpenEntry = openHomeEntry,
}: {
  /** What to offer, when not every entry can be started here (the phone). */
  entries?: HomeEntry[];
  onOpenEntry?: (entry: HomeEntry) => void;
} = {}) {
  const all = useMemo(() => homeEntries(), []);
  const entries = offered ?? all;
  const [filter, setFilter] = useState<HomeFilter>("all");
  const shown = filterHomeEntries(entries, filter);
  const headingId = useId();
  const describedBy = useId();
  return (
    <section className="studio-home-mosaic" aria-labelledby={headingId}>
      <div className="studio-home-mosaic-head">
        <h2 id={headingId}>{t("Start from a template")}</h2>
        <fieldset className="studio-home-filters" aria-label={t("Show")}>
          {FILTERS.map((option) => (
            <button
              key={option}
              type="button"
              className="studio-home-filter"
              aria-pressed={filter === option}
              onClick={() => setFilter(option)}
            >
              {homeFilterLabel(option)}{" "}
              <span className="studio-home-filter-count">
                {filterHomeEntries(entries, option).length}
              </span>
            </button>
          ))}
        </fieldset>
      </div>
      <ul className="studio-home-cards">
        {shown.map((entry, index) => (
          <li key={entry.key}>
            <button
              type="button"
              className="studio-home-card"
              aria-label={entry.name}
              aria-describedby={`${describedBy}-${index}`}
              onClick={() => onOpenEntry(entry)}
            >
              <span className="studio-home-card-cover">
                {entry.cover ? (
                  <img src={entry.cover} alt="" loading="lazy" decoding="async" />
                ) : null}
              </span>
              <span className="studio-home-card-kind">
                {entry.source === "template" ? t("Workflow") : t("Compose recipe")}
              </span>
              <span className="studio-home-card-name">{entry.name}</span>
              <span id={`${describedBy}-${index}`} className="studio-home-card-description">
                {entry.description}
              </span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
