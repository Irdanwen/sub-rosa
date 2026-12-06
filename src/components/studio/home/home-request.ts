// The home's request box, without its screen (ADR-0170): which qualities a
// model offers, the body a first image is asked with, and where the render
// lands. The render is made by the same calls as the Image desk
// (`generateImages`, `editImage`) and kept by the same save; only the filing
// into a Studio project is the home's own.

import { t } from "../../../lib/i18n";
import {
  deleteProject,
  LAST_PROJECT_KEY,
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

/** Puts a file that was just saved into its project, creating "Untitled
 * project" when the box pointed at a new one, and remembers it as the last
 * project so the projects list opens on it. The membership is written by the
 * native transaction every other filing uses, on the file's metadata and the
 * project's document together. */
export async function fileIntoProject(
  artifactId: string,
  target: string,
  projects: readonly ProjectSummary[],
): Promise<{ id: string; name: string }> {
  let project: { id: string; name: string };
  let created: { id: string; revision: number } | undefined;
  if (target === NEW_PROJECT) {
    const saved = await saveProject(newProject(t("Untitled project")), null);
    project = { id: saved.id, name: saved.name };
    created = { id: saved.id, revision: saved.revision };
  } else {
    const known = projects.find((entry) => entry.id === target);
    project = { id: target, name: known?.name ?? t("Untitled project") };
  }
  try {
    await organizeArtifact({
      id: artifactId,
      title: "",
      projectIds: [project.id],
      expectedProjectIds: [],
      expectedTitle: "",
    });
  } catch (cause) {
    // The project was made for this file alone: without it, it goes too,
    // or every failed filing would leave an empty "Untitled project".
    if (created) await deleteProject(created.id, created.revision).catch(() => undefined);
    throw cause;
  }
  try {
    window.localStorage.setItem(LAST_PROJECT_KEY, project.id);
  } catch {
    // Remembering the project is a nicety; the file is filed.
  }
  return project;
}
