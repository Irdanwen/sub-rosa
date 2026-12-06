// The Studio's places on the phone (ADR-0170): where a place the shared home
// names opens in the push stack, and what of the home's mosaic a phone can
// start. Kept apart from the screens so both rules are tested without one.

import type { StudioRoute } from "../../../../app/mobile/nav";
import type { HomeEntry } from "../../../studio/home/home-entries";
import type { StudioPlace } from "../../../studio/studio-place";
import { isApp } from "../../../../lib/studio/workflow/app";
import { resolveTemplateModels } from "../../../../lib/studio/workflow/template-models";
import type { Workflow } from "../../../../lib/studio/workflow/schema";
import type { MediaCatalog } from "../../../../lib/studio/types";

/** The screen a place of the shared home opens on the phone. A place the
 * phone has no screen for (a desk, the timeline, a film's sections) opens
 * nothing: the home never offers one there. */
export function routeOfPlace(place: StudioPlace): StudioRoute | undefined {
  switch (place.place) {
    case "project":
      // The timeline is the computer's: a phone opens the project's creation.
      return { view: "studio-project", projectId: place.projectId, mode: place.mode };
    case "projects":
      return { view: "studio-projects" };
    case "gallery":
      return { view: "studio-gallery" };
    case "apps":
      return { view: "studio-apps" };
    default:
      return undefined;
  }
}

/** The mosaic as a phone offers it: the templates a phone runs (an app's
 * form, ADR-0119) with a model for every step today, and every composer
 * recipe. A card that would open nothing is not drawn. Without a catalog
 * yet, no template is offered: what it would run on is not known. */
export function phoneHomeEntries(
  entries: readonly HomeEntry[],
  templates: readonly Workflow[],
  catalog: MediaCatalog | undefined,
): HomeEntry[] {
  const runnable = new Set(
    catalog
      ? templates
          .filter(
            (template) =>
              isApp(template) && resolveTemplateModels(template, catalog).missing.length === 0,
          )
          .map((template) => template.id)
      : [],
  );
  return entries.filter((entry) => entry.source === "recipe" || runnable.has(entry.id));
}

/** The route a mosaic card opens on the phone: a template opens its app's
 * form, a recipe asks for the picture to compose from first. */
export function routeOfEntry(entry: HomeEntry): StudioRoute {
  return entry.source === "template"
    ? { view: "studio-apps", templateId: entry.id }
    : { view: "studio-pick", tool: "compose", recipeId: entry.id };
}
