// What the home's mosaic offers (ADR-0170): every shipped workflow template
// and every composer recipe, each as one card with its shipped cover, sorted
// under the kind of media it is about so the filters can split them.

import { t } from "../../../lib/i18n";
import { composeCover } from "../../../lib/studio/compose/covers";
import { composePacks, customPack } from "../../../lib/studio/compose/packs";
import { workflowMakes } from "../../../lib/studio/workflow/library";
import { templateCover } from "../../../lib/studio/workflow/template-covers";
import { templateWorkflows } from "../../../lib/studio/workflow/templates";
import type { Workflow } from "../../../lib/studio/workflow/schema";

export type HomeMedia = "image" | "video" | "audio";
export type HomeFilter = "all" | HomeMedia;

export interface HomeEntry {
  /** Unique across both sources: `template:<id>` or `recipe:<pack id>`. */
  key: string;
  source: "template" | "recipe";
  /** The template id or the pack id, as the place that opens it knows it. */
  id: string;
  name: string;
  description: string;
  cover: string | undefined;
  media: HomeMedia;
}

const VIDEO_STEPS = new Set(["video"]);
const SOUND_STEPS = new Set(["tts", "music"]);

/** What a template is about, by the steps that make its result: a film is a
 * video even when it draws its pictures first, and a song with a cover is a
 * sound. Everything else makes pictures. */
export function templateMedia(workflow: Pick<Workflow, "nodes">): HomeMedia {
  const types = workflow.nodes.map((node) => node.type);
  if (types.some((type) => VIDEO_STEPS.has(type))) return "video";
  if (types.some((type) => SOUND_STEPS.has(type))) return "audio";
  return "image";
}

/** The templates in the library's order, then the recipes in the composer's. */
export function homeEntries(templates: readonly Workflow[] = templateWorkflows()): HomeEntry[] {
  const fromTemplates: HomeEntry[] = templates.map((template) => ({
    key: `template:${template.id}`,
    source: "template",
    id: template.id,
    name: template.name,
    // A card always says something: what the template says of itself, else
    // what its form says, else what it makes ("2 images, 1 video").
    description: template.description || template.app?.intro || workflowMakes(template),
    cover: templateCover(template.id),
    media: templateMedia(template),
  }));
  const packs = [...composePacks(), customPack("")];
  const fromRecipes: HomeEntry[] = packs.map((pack) => ({
    key: `recipe:${pack.id}`,
    source: "recipe",
    id: pack.id,
    name: pack.label,
    description: pack.description,
    cover: composeCover(pack.id),
    media: "image",
  }));
  return [...fromTemplates, ...fromRecipes];
}

export function filterHomeEntries(entries: readonly HomeEntry[], filter: HomeFilter): HomeEntry[] {
  return filter === "all" ? [...entries] : entries.filter((entry) => entry.media === filter);
}

export function homeFilterLabel(filter: HomeFilter): string {
  switch (filter) {
    case "all":
      return t("All");
    case "image":
      return t("Image");
    case "video":
      return t("Video");
    case "audio":
      return t("Audio");
  }
}
