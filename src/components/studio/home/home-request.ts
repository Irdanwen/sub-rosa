// The home's request box, without its screen (ADR-0170): which qualities a
// model offers, the body a first image is asked with, and where the render
// lands. The render is made by the same calls as the Image desk
// (`generateImages`, `editImage`) and kept by the same save; only the filing
// into a Studio project is the home's own.

import { t } from "../../../lib/i18n";
import {
  deleteProject,
  LAST_PROJECT_KEY,
  listArtifactMetadata,
  newProject,
  organizeArtifact,
  type ProjectSummary,
  saveProject,
} from "../../../lib/studio/projects";
import type { MediaModel } from "../../../lib/studio/types";

/** A new project is made only once there is something to put in it. */
export const NEW_PROJECT = "new";

/** What "Quality" can be set to on this model: the resolutions it publishes,
 * in its own words ("1K", "2K", "4K"). None when it publishes none, and the
 * control is then not drawn rather than drawn dead. */
export function qualityOptions(model: MediaModel | undefined): string[] {
  return model?.constraints?.resolutions ?? [];
}

/** The quality to ask for: the one chosen while the model still offers it,
 * else the model's own default, else its first. */
export function effectiveQuality(model: MediaModel | undefined, chosen: string): string {
  const options = qualityOptions(model);
  if (options.length === 0) return "";
  if (options.includes(chosen)) return chosen;
  const fallback = model?.constraints?.defaultResolution;
  return fallback && options.includes(fallback) ? fallback : options[0];
}

/** One picture, with the Image desk's defaults: no watermark, PNG, the
 * model's own aspect ratio. */
export function homeImageBody(
  model: MediaModel,
  prompt: string,
  quality: string,
): Record<string, unknown> {
  return {
    model: model.id,
    prompt,
    variants: 1,
    format: "png",
    hide_watermark: true,
    safe_mode: false,
    ...(quality ? { resolution: quality } : {}),
  };
}

/** The projects the box offers, newest first, archived ones left out. */
export function offeredProjects(projects: readonly ProjectSummary[]): ProjectSummary[] {
  return projects
    .filter((project) => !project.archived)
    .sort((left, right) => right.updatedAt.localeCompare(left.updatedAt));
}

/** Where the box points by default: the project last opened or made into,
 * while it still exists, else a new one. */
export function defaultTarget(projects: readonly ProjectSummary[], last: string | null): string {
  return last && projects.some((project) => project.id === last) ? last : NEW_PROJECT;
}

export function readLastProject(): string | null {
  try {
    return window.localStorage.getItem(LAST_PROJECT_KEY);
  } catch {
    return null;
  }
}

/** The project a render is headed for: the one chosen, or "Untitled project"
 * made for it. `created` marks one this request made, which goes away again
 * if nothing ends up in it. */
export interface FilingTarget {
  id: string;
  name: string;
  created?: { revision: number };
}

/** The project of one request, made at most once and only when first asked
 * for: when the render is handed to the queue (so the job row can name it
 * and Rust can file the picture even if this webview never comes back,
 * ADR-0170), or else when the picture lands. A render that fails before
 * either makes no project. */
export function projectResolver(target: string, projects: readonly ProjectSummary[]) {
  let pending: Promise<FilingTarget> | undefined;
  let made: FilingTarget | undefined;
  return {
    resolve(): Promise<FilingTarget> {
      pending ??= (async () => {
        if (target !== NEW_PROJECT) {
          const known = projects.find((entry) => entry.id === target);
          return { id: target, name: known?.name ?? t("Untitled project") };
        }
        const saved = await saveProject(newProject(t("Untitled project")), null);
        made = { id: saved.id, name: saved.name, created: { revision: saved.revision } };
        return made;
      })();
      return pending;
    },
    /** The project this request made, if it made one. */
    made: () => made,
  };
}

/** Takes away a project made for a render that never landed in it, or every
 * failed request would leave an empty "Untitled project" behind. */
export async function dropUnusedProject(project: FilingTarget | undefined): Promise<void> {
  if (!project?.created) return;
  // Only if no file is in it: Rust files a queued render the moment it
  // lands, without taking a revision, so the revision alone cannot tell.
  await deleteProject(project.id, project.created.revision, { onlyIfEmpty: true }).catch(
    () => undefined,
  );
}

/** Puts a file that was just saved into its project and remembers it as the
 * last project, so the projects list opens on it. The membership is written
 * by the native transaction every other filing uses, on the file's metadata
 * and the project's document together, starting from what is already
 * recorded: a queued render was filed by Rust the moment it landed, and the
 * project's document still gains it here for the readers that look there. */
export async function fileIntoProject(
  artifactId: string,
  project: FilingTarget,
): Promise<{ id: string; name: string }> {
  const current = (await listArtifactMetadata()).find((entry) => entry.id === artifactId);
  const members = current?.projectIds ?? [];
  await organizeArtifact({
    id: artifactId,
    title: current?.title ?? "",
    projectIds: [...new Set([...members, project.id])],
    expectedProjectIds: members,
    expectedTitle: current?.title ?? "",
  });
  try {
    window.localStorage.setItem(LAST_PROJECT_KEY, project.id);
  } catch {
    // Remembering the project is a nicety; the file is filed.
  }
  return { id: project.id, name: project.name };
}
