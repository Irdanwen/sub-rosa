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

export type StudioPlace =
  | { place: "home" }
  | { place: "desk"; desk: StudioDesk; tool?: ImageTool }
  | { place: "projects"; section: ProjectSection }
  | { place: "apps" }
  | { place: "gallery" };

export const STUDIO_HOME: StudioPlace = { place: "home" };

/** The place of the bar a place belongs to: a desk is reached from the home. */
export function locationOf(place: StudioPlace): StudioLocation {
  return place.place === "desk" ? "home" : place.place;
}

/**
 * Where a saved value opens now. Every value the Studio has ever saved still
 * lands where it did (ADR-0111 kept the eleven tabs before it, this keeps the
 * six after it); only "nothing saved yet" changes, from the image desk to the
 * home. "workflows" stays the Apps' saved name: the shell writes it.
 */
export function studioPlaceFor(saved: string | null): StudioPlace {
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
  }
}
