// Pick an item out of the gallery to fill an input slot.
//
// This inverts how the gallery reached the rest of the Studio. The existing
// affordance is a push: the gallery card carries a "Send to edit" button that
// knows its one destination and hardcodes it (`setMode("edit")`). That cannot
// serve a second slot without a second button, and it asks the user to go find
// the picture first and think about where it should land second.
//
// A pull reads the other way round: the slot being filled opens the gallery and
// takes what it needs, so every image input gets the affordance for free and
// none of them appears on the gallery card. Mobile already works this way (the
// reference picker's "From gallery" sheet); this is that idea on desktop.

import { IconPlay } from "central-icons-filled/IconPlay";
import { IconAudio } from "central-icons/IconAudio";
import { IconMagnifyingGlass } from "central-icons/IconMagnifyingGlass";
import {
  type KeyboardEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { artifactDataUrl, useArtifactThumbnail } from "../../lib/artifact-media";
import { t } from "../../lib/i18n";
import { isMobilePlatform } from "../../lib/mobile";
import { artifactSrc, listArtifacts } from "../../lib/studio/artifacts";
import {
  type BibleEntry,
  BIBLE_KIND_LABELS,
  BIBLE_ROLE_LABELS,
  listBibleEntries,
} from "../../lib/studio/bible";
import {
  AUDIO_KINDS,
  dayLabel,
  matchesQuery,
  type PickerView,
  pickableArtifacts,
  pickerViews,
} from "../../lib/studio/gallery-view";
import { EMPTY_LIBRARY, loadLibrary, type StudioLibrary } from "../../lib/studio/library";
import type { ArtifactKind, StudioArtifact } from "../../lib/studio/types";
import { Dialog } from "../ui/Dialog";
import { EmptyState, LoadFailed, NoMatches } from "../ui/EmptyState";
import { ErrorMessage } from "../ui/ErrorMessage";
import { SegmentedControl } from "../ui/SegmentedControl";
import { Spinner } from "../ui/Spinner";

const DEFAULT_KINDS: ArtifactKind[] = ["image"];

/** Past two rows of tiles, the dialog takes its full height. */
const ROOMY_AT = 10;

const VIEW_LABELS: Record<PickerView, () => string> = {
  all: () => t("All"),
  image: () => t("Images"),
  video: () => t("Videos"),
  audio: () => t("Audio"),
  favorites: () => t("Favorites"),
};

/** What a tile is called: its title, else its prompt, else when it was made.
 * A file the app adopted from disk has lost its prompt, and its file name is a
 * UUID nobody can read. */
export function pickLabel(artifact: StudioArtifact): string {
  return (
    artifact.title?.trim() ||
    artifact.prompt.trim() ||
    t("Untitled · {day}", { day: dayLabel(artifact.createdAt) })
  );
}

/** A tile's accessible name: what it is called, and what kind of file it is
 * when that is not a picture, since the play mark and the sound mark are
 * only drawn. */
function tileLabel(artifact: StudioArtifact): string {
  const name = pickLabel(artifact);
  if (artifact.kind === "video") return t("{name} (video)", { name });
  if (AUDIO_KINDS.includes(artifact.kind)) return t("{name} (sound)", { name });
  return name;
}

type Tile = { key: string; artifact: StudioArtifact; entry?: BibleEntry; role?: string };

export function GalleryPicker({
  onPick,
  onClose,
  title,
  description,
  kinds = DEFAULT_KINDS,
  resolveData = true,
  offerBible = true,
}: {
  /**
   * The picked item as a data URI (empty when `resolveData` is off), plus the
   * artifact it came from - and, when it was picked out of the bible, the
   * entry it belongs to. That third argument is what lets a slot carry a
   * character's invariant traits along with their face, which is the whole
   * reason for having named them.
   */
  onPick: (dataUri: string, artifact: StudioArtifact, entry?: BibleEntry) => void;
  onClose: () => void;
  title?: string;
  description?: string;
  /** Which gallery buckets to offer. Defaults to images. */
  kinds?: ArtifactKind[];
  /** Read the item's bytes into a data URI on pick. Callers that only need
   * the artifact reference (the workflow asset node) turn this off — reading
   * a whole clip for its id would be waste. */
  resolveData?: boolean;
  /** Offer the bible above the raw gallery. On by default: a slot filled from
   * a named character is the whole point of having named one. */
  offerBible?: boolean;
}) {
  // undefined while loading, null when the gallery could not be listed.
  const [artifacts, setArtifacts] = useState<StudioArtifact[] | null | undefined>(undefined);
  const [attempt, setAttempt] = useState(0);
  const [bible, setBible] = useState<BibleEntry[]>([]);
  // undefined while loading, null when it could not be read.
  const [library, setLibrary] = useState<StudioLibrary | null | undefined>(undefined);
  const [view, setView] = useState<PickerView>("all");
  const [query, setQuery] = useState("");
  const [activeKey, setActiveKey] = useState<string | undefined>(undefined);
  const [busyId, setBusyId] = useState<string | undefined>(undefined);
  const [error, setError] = useState<string | undefined>(undefined);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  // A value-stable key: callers pass fresh array literals on every render.
  const kindsKey = kinds.join(",");
  // Without the library nothing can be said about favourites: no filter
  // rather than a filter that wrongly says there are none.
  const views = useMemo(
    () =>
      pickerViews(kindsKey.split(",") as ArtifactKind[]).filter(
        (value) => value !== "favorites" || library !== null,
      ),
    [kindsKey, library],
  );

  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` is how "Try again" asks for the listing once more
  useEffect(() => {
    let cancelled = false;
    const wanted = new Set(kindsKey.split(","));
    setArtifacts(undefined);
    listArtifacts()
      .then((entries) => {
        if (!cancelled) setArtifacts(entries.filter((entry) => wanted.has(entry.kind)));
      })
      .catch(() => {
        // A gallery that cannot be listed is a failure to say, not an empty
        // gallery.
        if (!cancelled) setArtifacts(null);
      });
    return () => {
      cancelled = true;
    };
  }, [kindsKey, attempt]);

  // Favourites and hidden files. The tiles wait for them, so a hidden file
  // never shows for a moment and then goes. If they cannot be read, the
  // picker shows everything, as it did before it knew about them.
  useEffect(() => {
    let cancelled = false;
    loadLibrary()
      .then((loaded) => {
        if (!cancelled) setLibrary(loaded);
      })
      .catch(() => {
        if (!cancelled) setLibrary(null);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (!offerBible) return;
    let cancelled = false;
    listBibleEntries()
      .then((entries) => {
        if (!cancelled) setBible(entries);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [offerBible]);

  const visible = useMemo(
    () =>
      artifacts && library !== undefined
        ? pickableArtifacts(artifacts, library ?? EMPTY_LIBRARY, { view, query })
        : [],
    [artifacts, library, view, query],
  );

  /**
   * The bible, reduced to what this slot can actually take.
   *
   * A reference is a pointer, and the gallery is reconciled against the disk,
   * so an entry can legitimately have references to files that are no longer
   * there. Those are simply not offered - the Bible tab is where a broken
   * reference gets reported and dealt with, not a picker in the middle of
   * somebody's shot. Shown in "All" only; a search finds an entry by its
   * name as well as by what its pictures were made from.
   */
  const bibleSections = useMemo(() => {
    if (!artifacts || library === undefined || view !== "all") return [];
    // Every reference the slot can take, hidden or not: hiding a portrait to
    // tidy the gallery must not take the character out of a shot.
    const offered = new Map(artifacts.map((artifact) => [artifact.id, artifact]));
    const needle = query.trim().toLowerCase();
    return bible
      .map((entry) => {
        const byName = needle !== "" && entry.name.toLowerCase().includes(needle);
        return {
          entry,
          tiles: entry.refs.flatMap((reference): Tile[] => {
            const artifact = offered.get(reference.artifactId);
            if (!artifact || !(byName || matchesQuery(artifact, needle))) return [];
            return [
              {
                key: `bible:${reference.id}`,
                artifact,
                entry,
                role: BIBLE_ROLE_LABELS[reference.role],
              },
            ];
          }),
        };
      })
      .filter((section) => section.tiles.length > 0);
  }, [bible, artifacts, library, view, query]);

  const rest: Tile[] = useMemo(
    () => visible.map((artifact) => ({ key: `gallery:${artifact.id}`, artifact })),
    [visible],
  );

  // One tab stop for the whole grid (a roving tabindex): Tab moves past the
  // tiles, the arrows move between them.
  const order = useMemo(
    () => [...bibleSections.flatMap((section) => section.tiles), ...rest].map((tile) => tile.key),
    [bibleSections, rest],
  );
  const tabStop = activeKey !== undefined && order.includes(activeKey) ? activeKey : order[0];

  const pick = useCallback(
    async (artifact: StudioArtifact, entry?: BibleEntry) => {
      setBusyId(artifact.id);
      setError(undefined);
      try {
        // Read through the media loader rather than building the data URI by
        // hand: it derives the mime from the file rather than assuming PNG,
        // which a jpeg or webp source would otherwise be mislabelled as.
        onPick(resolveData ? await artifactDataUrl(artifact) : "", artifact, entry);
        onClose();
      } catch {
        setError(t("Couldn't read that item from the gallery."));
      } finally {
        setBusyId(undefined);
      }
    },
    [onPick, onClose, resolveData],
  );

  const move = useCallback((event: KeyboardEvent<HTMLDivElement>) => {
    const from = (event.target as HTMLElement).closest<HTMLElement>("[data-pick]");
    const container = scrollRef.current;
    if (!from || !container) return;
    const cells = [...container.querySelectorAll<HTMLElement>("[data-pick]")];
    const index = cells.indexOf(from);
    const target = nextCell(cells, index, event.key);
    if (target === undefined) return;
    event.preventDefault();
    const cell = cells[target];
    setActiveKey(cell.dataset.pick);
    cell.focus();
    cell.scrollIntoView?.({ block: "nearest" });
  }, []);

  const tile = (item: Tile, label: string) => (
    <button
      key={item.key}
      type="button"
      className="studio-picker-cell"
      data-pick={item.key}
      tabIndex={item.key === tabStop ? 0 : -1}
      disabled={busyId !== undefined}
      aria-label={label}
      onFocus={() => setActiveKey(item.key)}
      onClick={() => void pick(item.artifact, item.entry)}
    >
      <PickerTile artifact={item.artifact} />
      {item.role ? (
        <span className="studio-picker-role">{item.role}</span>
      ) : (
        <span className="studio-picker-name" aria-hidden>
          {label}
        </span>
      )}
      {busyId === item.artifact.id ? (
        <span className="studio-picker-busy">
          <Spinner aria-label={t("Loading")} />
        </span>
      ) : null}
    </button>
  );

  let content: ReactNode;
  if (artifacts === null) {
    content = (
      <LoadFailed
        title={t("Couldn't open the gallery.")}
        onRetry={() => setAttempt((count) => count + 1)}
      />
    );
  } else if (artifacts === undefined || library === undefined) {
    content = (
      <div className="studio-picker-empty">
        <Spinner aria-label={t("Loading the gallery")} />
      </div>
    );
  } else if (artifacts.length === 0) {
    content = (
      <EmptyState
        size="compact"
        title={t("Nothing here yet. Media you generate, edit, or capture lands in the gallery.")}
      />
    );
  } else if (order.length === 0 && query.trim()) {
    content = (
      <NoMatches message={t("Nothing matches that search.")} onClear={() => setQuery("")} />
    );
  } else if (order.length === 0 && view === "all") {
    // Something is in the gallery, and all of it is hidden there.
    content = (
      <EmptyState
        size="compact"
        title={t("Everything here is hidden in the gallery.")}
        description={t("Show it again from the gallery's Hidden view to pick it.")}
      />
    );
  } else if (order.length === 0) {
    content = (
      <EmptyState
        size="compact"
        title={view === "favorites" ? t("No favorites yet.") : t("Nothing here yet.")}
        description={
          view === "favorites" ? t("Mark a favorite with the heart in the gallery.") : undefined
        }
        action={
          <button type="button" className="empty-state-button" onClick={() => setView("all")}>
            {t("Show all")}
          </button>
        }
      />
    );
  } else {
    content = (
      <>
        {bibleSections.map((section) => (
          <section key={section.entry.id} className="studio-picker-section">
            <h3 className="studio-picker-section-title">
              {section.entry.name}
              <span> {BIBLE_KIND_LABELS[section.entry.kind]?.toLowerCase()}</span>
            </h3>
            <div className="studio-picker-grid">
              {section.tiles.map((item) =>
                tile(
                  item,
                  t("{name}, {role}", { name: section.entry.name, role: item.role ?? "" }),
                ),
              )}
            </div>
          </section>
        ))}
        {rest.length > 0 ? (
          <section className="studio-picker-section">
            {bibleSections.length > 0 ? (
              <h3 className="studio-picker-section-title">{t("Everything else")}</h3>
            ) : null}
            <div className="studio-picker-grid">
              {rest.map((item) => tile(item, tileLabel(item.artifact)))}
            </div>
          </section>
        ) : null}
      </>
    );
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title={title ?? t("Choose from the gallery")}
      description={description ?? t("Pick an image you have already produced.")}
      width={720}
      // Many files: one height whatever the filter keeps, so a filter does not
      // make the dialog jump. A few: no tall empty sheet around them.
      className={
        artifacts && artifacts.length > ROOMY_AT
          ? "studio-picker-dialog studio-picker-dialog-tall"
          : "studio-picker-dialog"
      }
      // On a computer the search takes the focus, so typing starts a search.
      // On a phone that would open the keyboard over the pictures.
      initialFocusSelector={isMobilePlatform() ? undefined : ".studio-picker-search input"}
    >
      <div className="dialog-body studio-picker">
        <div className="studio-picker-bar">
          <SegmentedControl
            value={view}
            onValueChange={setView}
            aria-label={t("Gallery view")}
            options={views.map((value) => ({ value, label: VIEW_LABELS[value]() }))}
          />
          <label className="studio-picker-search">
            <IconMagnifyingGlass size={14} aria-hidden />
            <input
              type="search"
              value={query}
              placeholder={t("Search the gallery")}
              aria-label={t("Search the gallery")}
              onChange={(event) => setQuery(event.currentTarget.value)}
            />
          </label>
        </div>
        {/* biome-ignore lint/a11y/noStaticElementInteractions: the arrows are
            handled once for every tile it holds (a roving tabindex) */}
        <div ref={scrollRef} className="studio-picker-scroll" onKeyDown={move}>
          {content}
        </div>
        {error ? <ErrorMessage>{error}</ErrorMessage> : null}
      </div>
    </Dialog>
  );
}

/**
 * Where an arrow key goes from tile `index`. Left and right walk the reading
 * order; up and down go to the nearest tile in the row above or below, read
 * from the layout, so they cross from one section's grid into the next the
 * way the eye does. Home and End go to the ends.
 */
export function nextCell(cells: HTMLElement[], index: number, key: string): number | undefined {
  if (index < 0) return undefined;
  if (key === "ArrowLeft") return index > 0 ? index - 1 : undefined;
  if (key === "ArrowRight") return index < cells.length - 1 ? index + 1 : undefined;
  if (key === "Home") return 0;
  if (key === "End") return cells.length - 1;
  if (key !== "ArrowDown" && key !== "ArrowUp") return undefined;
  const rects = cells.map((cell) => cell.getBoundingClientRect());
  const here = rects[index];
  const down = key === "ArrowDown";
  const centre = (rect: DOMRect) => rect.left + rect.width / 2;
  let rowTop: number | undefined;
  for (const rect of rects) {
    const beyond = down ? rect.top > here.top + 1 : rect.top < here.top - 1;
    if (!beyond) continue;
    if (rowTop === undefined || (down ? rect.top < rowTop : rect.top > rowTop)) rowTop = rect.top;
  }
  if (rowTop === undefined) return undefined;
  let best: number | undefined;
  for (const [i, rect] of rects.entries()) {
    if (Math.abs(rect.top - rowTop) > 1) continue;
    if (
      best === undefined ||
      Math.abs(centre(rect) - centre(here)) < Math.abs(centre(rects[best]) - centre(here))
    ) {
      best = i;
    }
  }
  return best;
}

/** Images stream from disk; a clip shows its poster, decoded once and cached
 * (decoding every clip of a gallery in the webview at once is what froze it);
 * a sound shows what it is. */
function PickerTile({ artifact }: { artifact: StudioArtifact }) {
  if (artifact.kind === "image") {
    // The phone's webview has no asset protocol (the phone's Retouch opens
    // this picker): it shows the downscaled still read over IPC instead.
    return isMobilePlatform() ? (
      <PhoneImageTile artifact={artifact} />
    ) : (
      <img src={artifactSrc(artifact)} alt="" loading="lazy" decoding="async" />
    );
  }
  if (AUDIO_KINDS.includes(artifact.kind)) {
    return (
      <span className="studio-picker-sound" aria-hidden>
        <IconAudio size={24} />
      </span>
    );
  }
  return <ClipTile artifact={artifact} />;
}

function PhoneImageTile({ artifact }: { artifact: StudioArtifact }) {
  const thumbnail = useArtifactThumbnail(artifact);
  return thumbnail ? (
    <img src={thumbnail.src} alt="" decoding="async" />
  ) : (
    <span className="studio-picker-sound" aria-hidden />
  );
}

function ClipTile({ artifact }: { artifact: StudioArtifact }) {
  const thumbnail = useArtifactThumbnail(artifact);
  return (
    <>
      {thumbnail?.kind === "still" ? (
        <img src={thumbnail.src} alt="" loading="lazy" decoding="async" />
      ) : (
        <span className="studio-picker-sound" aria-hidden />
      )}
      <span className="studio-picker-play" aria-hidden>
        <IconPlay size={12} />
      </span>
    </>
  );
}
