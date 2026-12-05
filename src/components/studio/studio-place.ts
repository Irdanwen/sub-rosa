// Where the Studio is (ADR-0170): one of four places, or a desk reached from
// the home, or a section of the projects. Kept apart from the view so the
// resolver of saved values can be tested without rendering the Studio.

import type { ImageTool } from "./ImageStudio";

/** The four places of the Studio's bar. */
export type StudioLocation = "home" | "projects" | "apps" | "gallery";

/** The generation desks. Until the project's creation panel takes them over
 * (B3), they are reached from the home's tiles and live under it. */
export type StudioDesk = "image" | "video" | "audio";

export type ProjectSection = "films" | "bible" | "assemble";

/** The kinds of media the creation panel makes, one tab each. */
export type CreateMode = StudioDesk;

/** A section of a film project, opened from a project's creation space. */
export type FilmSection = "script" | "shots" | "bible" | "music" | "montage";

export type StudioPlace =
  | { place: "home" }
  | { place: "desk"; desk: StudioDesk; tool?: ImageTool }
  | {
      place: "projects";
      section: ProjectSection;
      open?: { projectId: string; section: FilmSection };
    }
  /** One project's creation space (ADR-0170). Without an id, an "Untitled
   * project" that is made by its first render. */
  | { place: "project"; projectId?: string; mode: CreateMode }
  | { place: "apps" }
  | { place: "gallery" };

export const STUDIO_HOME: StudioPlace = { place: "home" };

/** The place of the bar a place belongs to: a desk is reached from the home. */
export function locationOf(place: StudioPlace): StudioLocation {
  if (place.place === "desk") return "home";
  if (place.place === "project") return "projects";
  return place.place;
}

/** What a project id may look like in a saved place: what `studio_project`
 * accepts, and nothing that could read as another value. */
function savedProjectId(id: string): string | undefined {
  return /^[A-Za-z0-9_-]{1,128}$/.test(id) ? id : undefined;
}

const CREATE_MODES: readonly CreateMode[] = ["image", "video", "audio"];

/**
 * Where a saved value opens now. Every value the Studio has ever saved still
 * lands where it did (ADR-0111 kept the eleven tabs before it, this keeps the
 * six after it); only "nothing saved yet" changes, from the image desk to the
 * home. "workflows" stays the Apps' saved name: the shell writes it.
 */
export function studioPlaceFor(saved: string | null): StudioPlace {
  // "project:<mode>" or "project:<mode>:<id>": a project's creation space.
  if (saved?.startsWith("project:")) {
    const [, mode, id] = saved.split(":");
    if (!CREATE_MODES.includes(mode as CreateMode)) return STUDIO_HOME;
    const projectId = id ? savedProjectId(id) : undefined;
    if (id && !projectId) return STUDIO_HOME;
    return { place: "project", mode: mode as CreateMode, projectId };
  }
  switch (saved) {
    case "home":
      return STUDIO_HOME;
    case "image":
    case "video":
    case "audio":
      return { place: "desk", desk: saved };
    // "music" is the audio tab's old name; "start" was a tab before ADR-0111
    // and opened on the image desk.
    case "music":
      return { place: "desk", desk: "audio" };
    case "start":
      return { place: "desk", desk: "image" };
    case "retouch":
    case "compose":
      return { place: "desk", desk: "image", tool: saved };
    case "workflows":
    case "apps":
      return { place: "apps" };
    case "gallery":
      return { place: "gallery" };
    case "projects":
    case "films":
    case "film":
      return { place: "projects", section: "films" };
    case "bible":
    case "assemble":
      return { place: "projects", section: saved };
    default:
      return STUDIO_HOME;
  }
}

/** What is remembered of a place: the most specific value the resolver reads
 * back to the same place, in the names the shell already writes. */
export function savedNameOf(place: StudioPlace): string {
  switch (place.place) {
    case "home":
      return "home";
    case "desk":
      return place.desk === "image" && (place.tool === "retouch" || place.tool === "compose")
        ? place.tool
        : place.desk;
    case "projects":
      return place.section === "films" ? "projects" : place.section;
    case "apps":
      return "workflows";
    case "gallery":
      return "gallery";
    case "project":
      // An id that could not be read back is not written: the space then
      // reopens on an untitled project rather than on the home.
      return place.projectId && savedProjectId(place.projectId)
        ? `project:${place.mode}:${place.projectId}`
        : `project:${place.mode}`;
  }
}
