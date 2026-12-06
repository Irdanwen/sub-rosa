import { intlLocale, t } from "../i18n";
import { markOf, type StudioLibrary } from "./library";
import type { ArtifactKind, StudioArtifact } from "./types";

/** The gallery's views. A kind view (all, image, video, audio) shows what is
 * in no folder; a folder shows its own; favourites and hidden cut across. */
export type GalleryView =
  | "all"
  | "image"
  | "video"
  | "audio"
  | "favorites"
  | "collections"
  | "hidden"
  /** A project's media only (ADR-0170): what came from outside the app,
   * and what is 4K or larger. They cut across, like favourites. */
  | "imported"
  | "4k";

export const AUDIO_KINDS: ArtifactKind[] = ["music", "speech", "sfx"];

export type GalleryFilter = {
  view: GalleryView;
  /** The open folder, for the `collections` view. */
  collectionId?: string | null;
  query?: string;
  /** A project's media: only the files that belong to it. `null` is a
   * project not made yet, which holds nothing. Absent, the whole gallery. */
  projectId?: string | null;
};

/** The long side a file must reach to read as 4K. */
const FOUR_K_LONG_SIDE = 3840;

/** A file someone brought in rather than made here: an import names no
 * model and carries no origin (`import-asset.ts`). */
export function isImported(item: StudioArtifact): boolean {
  // A still read out of a clip, a retouch and a continued shot are saved
  // without a model too, but were made here.
  return !item.model && !item.origin && !item.sourceArtifactId && !item.edit && !item.parentId;
}

/** A picture or clip whose measured long side is 4K or more. A file not
 * measured yet is not counted: the measure arrives the first time it shows. */
export function isFourK(item: StudioArtifact): boolean {
  return Math.max(item.width ?? 0, item.height ?? 0) >= FOUR_K_LONG_SIDE;
}

/** Whether a file belongs to a project: its native membership (ADR-0170). */
export function inProject(item: StudioArtifact, projectId: string): boolean {
  return Boolean(item.projectIds?.includes(projectId));
}

/** What the gallery shows, shared by the phone and the desktop. A file filed
 * in a folder leaves the kind views, as a note filed in a folder leaves the
 * notes list; a search still finds it, so it is never out of reach. */
export function visibleArtifacts(
  items: StudioArtifact[],
  library: StudioLibrary,
  { view, collectionId = null, query = "", projectId }: GalleryFilter,
): StudioArtifact[] {
  const needle = query.trim().toLowerCase();
  return items.filter((item) => {
    if (projectId === null) return false;
    if (projectId !== undefined && !inProject(item, projectId)) return false;
    const mark = markOf(library, item);
    if (view === "hidden") {
      if (!mark?.hidden) return false;
    } else if (mark?.hidden) {
      return false;
    }
    if (view === "image" && item.kind !== "image") return false;
    if (view === "video" && item.kind !== "video") return false;
    if (view === "audio" && !AUDIO_KINDS.includes(item.kind)) return false;
    if (view === "favorites" && !mark?.favorite) return false;
    if (view === "imported" && !isImported(item)) return false;
    if (view === "4k" && !isFourK(item)) return false;
    if (view === "collections" && (!collectionId || mark?.collectionId !== collectionId)) {
      return false;
    }
    if (!needle) return !(isKindView(view) && isFiled(library, mark?.collectionId));
    return [item.prompt, item.model, item.title].some((field) =>
      (field ?? "").toLowerCase().includes(needle),
    );
  });
}

/** The views a gallery picker offers. "All" and "Favorites" always; a kind
 * only when the slot takes more than that kind, since a slot that takes
 * nothing but images has nothing for an "Images" filter to remove. */
export type PickerView = Extract<GalleryView, "all" | "image" | "video" | "audio" | "favorites">;

export function pickerViews(kinds: readonly ArtifactKind[]): PickerView[] {
  const takesAudio = kinds.some((kind) => AUDIO_KINDS.includes(kind));
  const buckets = [
    kinds.includes("image") ? ("image" as const) : null,
    kinds.includes("video") ? ("video" as const) : null,
    takesAudio ? ("audio" as const) : null,
  ].filter((view): view is "image" | "video" | "audio" => view !== null);
  return ["all", ...(buckets.length > 1 ? buckets : []), "favorites"];
}

/** What a gallery picker offers. Unlike the gallery's own views, a file
 * filed in a folder stays in "All": the picker has no folders, and a file it
 * cannot reach is a file the slot cannot take. Hidden files stay hidden, as
 * they do everywhere but the Hidden view. */
export function pickableArtifacts(
  items: StudioArtifact[],
  library: StudioLibrary,
  { view, query = "" }: { view: PickerView; query?: string },
): StudioArtifact[] {
  const needle = query.trim().toLowerCase();
  return items.filter((item) => {
    const mark = markOf(library, item);
    if (mark?.hidden) return false;
    if (view === "image" && item.kind !== "image") return false;
    if (view === "video" && item.kind !== "video") return false;
    if (view === "audio" && !AUDIO_KINDS.includes(item.kind)) return false;
    if (view === "favorites" && !mark?.favorite) return false;
    return matchesQuery(item, needle);
  });
}

/** Whether a file answers a search, already trimmed and lower-cased: by what
 * made it (prompt, model) or by what it is called. An empty search keeps all. */
export function matchesQuery(item: StudioArtifact, needle: string): boolean {
  return (
    !needle ||
    [item.prompt, item.model, item.title].some((field) =>
      (field ?? "").toLowerCase().includes(needle),
    )
  );
}

/** Filed in a folder that still exists. A folder deleted on another device
 * while this one filed into it must not leave a file nowhere to be seen. */
function isFiled(library: StudioLibrary, collectionId: string | null | undefined): boolean {
  return Boolean(collectionId && library.collections.some((folder) => folder.id === collectionId));
}

/** Whether a kind view is empty only because its files are all filed: there
 * is a visible file of that kind in some folder. */
export function filedOutOfView(
  items: StudioArtifact[],
  library: StudioLibrary,
  view: GalleryView,
): boolean {
  if (!isKindView(view)) return false;
  return items.some((item) => {
    const mark = markOf(library, item);
    if (mark?.hidden || !isFiled(library, mark?.collectionId)) return false;
    if (view === "image") return item.kind === "image";
    if (view === "video") return item.kind === "video";
    if (view === "audio") return AUDIO_KINDS.includes(item.kind);
    return true;
  });
}

function isKindView(view: GalleryView) {
  return view === "all" || view === "image" || view === "video" || view === "audio";
}

/** "Today", "Yesterday", then a written date. */
export function dayLabel(createdAt: number): string {
  const date = new Date(createdAt);
  const today = new Date();
  const startOf = (value: Date) =>
    new Date(value.getFullYear(), value.getMonth(), value.getDate()).getTime();
  const days = Math.round((startOf(today) - startOf(date)) / 86_400_000);
  if (days <= 0) return t("Today");
  if (days === 1) return t("Yesterday");
  return date.toLocaleDateString(intlLocale(), {
    weekday: days < 7 ? "long" : undefined,
    month: "short",
    day: "numeric",
    year: date.getFullYear() === today.getFullYear() ? undefined : "numeric",
  });
}

/** The visible files under their day, newest day first as they come. */
export function groupByDay(items: StudioArtifact[]): [string, StudioArtifact[]][] {
  const buckets = new Map<string, StudioArtifact[]>();
  for (const item of items) {
    const label = dayLabel(item.createdAt);
    const bucket = buckets.get(label);
    if (bucket) bucket.push(item);
    else buckets.set(label, [item]);
  }
  return [...buckets.entries()];
}
