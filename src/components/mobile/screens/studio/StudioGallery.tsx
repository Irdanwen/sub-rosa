// The gallery and a project's media on the phone (ADR-0170): everything the
// Studio made, or one project's files, organised the way a person keeps
// photos. Kinds, favourites, imports and 4K to narrow it, collections, a long
// press for what can be done to one item, a drag to select many, a pinch to
// change how many fit on a row, and a hidden section kept out of the way.
// Files come in from Photos or Files; a render that lands rises into place
// once, with the chime, by the same rule as the desktop (lib/studio/arrival).
// Organisation is stored natively and travels with the account (ADR-0073);
// posters and measures come filed with each item, so a tile paints without
// decoding anything.

import { IconHeart as IconHeartFilled } from "central-icons-filled/IconHeart";
import { IconPlay } from "central-icons-filled/IconPlay";
import { IconAudio } from "central-icons/IconAudio";
import { IconCameraSparkle } from "central-icons/IconCameraSparkle";
import { IconCheckmark1Small } from "central-icons/IconCheckmark1Small";
import { IconChevronLeftMedium } from "central-icons/IconChevronLeftMedium";
import { IconEyeSlash } from "central-icons/IconEyeSlash";
import { IconFolder1 } from "central-icons/IconFolder1";
import { IconFolderAddRight } from "central-icons/IconFolderAddRight";
import { IconHeart } from "central-icons/IconHeart";
import { IconLayoutGrid1 } from "central-icons/IconLayoutGrid1";
import { IconMagnifyingGlass } from "central-icons/IconMagnifyingGlass";
import { IconPlusMedium } from "central-icons/IconPlusMedium";
import { IconMicrophone } from "central-icons/IconMicrophone";
import { IconShareOs } from "central-icons/IconShareOs";
import { IconSoundFx } from "central-icons/IconSoundFx";
import { IconTrashCan } from "central-icons/IconTrashCan";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import {
  type CSSProperties,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import {
  evictArtifactDataUrl,
  useArtifactThumbnail,
  useTrackShape,
} from "../../../../lib/artifact-media";
import { hapticNotify, hapticSelection } from "../../../../lib/haptics";
import { t } from "../../../../lib/i18n";
import { useLongPress } from "../../../../lib/long-press";
import { isMobilePlatform } from "../../../../lib/mobile";
import { deleteArtifact } from "../../../../lib/studio/artifacts";
import { useArrivalMarks } from "../../../../lib/studio/arrival";
import { messageFromError } from "../../../../lib/errors";
import { assetKindOf, importAssetFile } from "../../../../lib/studio/import-asset";
import { darkroomSeed, darkroomWave } from "../../../../lib/studio/darkroom";
import {
  canMark,
  deleteCollection,
  EMPTY_LIBRARY,
  loadLibrary,
  markArtifacts,
  markOf,
  saveCollection,
  type StudioCollection,
  type StudioLibrary,
  withMarks,
} from "../../../../lib/studio/library";
import { requestCompose } from "../../../../lib/studio/compose/jobs";
import {
  AUDIO_KINDS,
  filedOutOfView,
  type GalleryView,
  inProject,
  visibleArtifacts,
} from "../../../../lib/studio/gallery-view";
import { requestRetouch, shareVersionFile } from "../../../../lib/studio/retouch/jobs";
import type { ArtifactKind, StudioArtifact } from "../../../../lib/studio/types";
import { saveToPhotos } from "../../../../lib/tauri";
import { EmptyState } from "../../../ui/EmptyState";
import { Spinner } from "../../../ui/Spinner";
import { ActionSheet, type SheetAction } from "../../ActionSheet";
import { NameSheet } from "../../NameSheet";
import { OptionSheet } from "../../OptionSheet";
import { sheetHost } from "../../sheet-host";
import { formatNoteTime } from "../NoteRow";
import { dayLabel, formatClipLength } from "./StudioLibrary";

type View = GalleryView;

const COLUMNS_KEY = "subrosa:studio:gallery-columns";
const MIN_COLUMNS = 1;
const MAX_COLUMNS = 4;

function readColumns(): number {
  try {
    const value = Number(window.localStorage.getItem(COLUMNS_KEY));
    return value >= MIN_COLUMNS && value <= MAX_COLUMNS ? value : 3;
  } catch {
    return 3;
  }
}

function writeColumns(value: number): void {
  try {
    window.localStorage.setItem(COLUMNS_KEY, String(value));
  } catch {
    // A remembered density is a nicety.
  }
}

/** A sheet portaled to the shell: inside the scrolling gallery a fixed layer
 * would position against the stack's transformed ancestor. */
function Portal({ children }: { children: ReactNode }) {
  return createPortal(children, sheetHost());
}

/** What the import button offers: the kinds the Studio keeps. On a phone the
 * picker it opens is the system's: Photos, the camera, or Files. */
const IMPORT_ACCEPT = "image/*,video/*,audio/*";

export function StudioGallery({
  items: everything,
  projectId,
  onImported,
  onOpen,
  onChanged,
  onContinueShot,
  onReusePrompt,
  pending = [],
  libraryVersion = 0,
}: {
  items: StudioArtifact[];
  /** A project's media rather than the whole gallery: only its files, and
   * the views a creation needs (imported, 4K). */
  projectId?: string;
  /** Offers the import button, and files what it brought in where it
   * belongs (the project). Never throws. */
  onImported?: (artifact: StudioArtifact) => Promise<void>;
  /** Opens one item in the viewer, with the list it was opened from (for
   * swiping to the next one). */
  onOpen: (artifact: StudioArtifact, among: StudioArtifact[]) => void;
  onChanged: () => void;
  onContinueShot?: (artifact: StudioArtifact) => void;
  onReusePrompt?: (artifact: StudioArtifact) => void;
  /** Renders on their way, with what was asked when a row says it. */
  pending?: { key: string; label?: string }[];
  /** Bumped by whoever else changes marks (the viewer), so the grid rereads. */
  libraryVersion?: number;
}) {
  const [library, setLibrary] = useState<StudioLibrary>(EMPTY_LIBRARY);
  const [view, setView] = useState<View>("all");
  const [collectionId, setCollectionId] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [columns, setColumnsState] = useState(readColumns);
  const [selecting, setSelecting] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  const [menuFor, setMenuFor] = useState<StudioArtifact | null>(null);
  const [filing, setFiling] = useState<StudioArtifact[] | null>(null);
  const [naming, setNaming] = useState<
    | { mode: "create"; files?: StudioArtifact[] }
    | { mode: "rename"; collection: StudioCollection }
    | null
  >(null);
  const [collectionMenu, setCollectionMenu] = useState<StudioCollection | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<StudioArtifact[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [importing, setImporting] = useState(0);
  const [importError, setImportError] = useState<string | null>(null);
  const importInput = useRef<HTMLInputElement>(null);

  // What this grid holds: a project's files, or every file. Everything a
  // count or a cover reads is scoped the same way.
  const items = useMemo(
    () =>
      projectId === undefined
        ? everything
        : everything.filter((item) => inProject(item, projectId)),
    [everything, projectId],
  );
  // A render that lands here rises into place once, and the chime says so.
  const { arrived, observe, settle } = useArrivalMarks();
  useEffect(() => {
    observe(items);
  }, [items, observe]);

  const refreshLibrary = useCallback(() => {
    loadLibrary()
      .then(setLibrary)
      .catch(() => undefined);
  }, []);
  // Reread on mount, and again each time someone else (the viewer) changes a
  // mark and bumps the version.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the version is the trigger, not an input
  useEffect(() => {
    refreshLibrary();
  }, [refreshLibrary, libraryVersion]);

  const setColumns = useCallback((value: number) => {
    const next = Math.min(MAX_COLUMNS, Math.max(MIN_COLUMNS, value));
    setColumnsState(next);
    writeColumns(next);
  }, []);

  const noticeTimer = useRef<number | undefined>(undefined);
  const flash = useCallback((text: string) => {
    setNotice(text);
    window.clearTimeout(noticeTimer.current);
    noticeTimer.current = window.setTimeout(() => setNotice(null), 1800);
  }, []);
  useEffect(() => () => window.clearTimeout(noticeTimer.current), []);

  /** Changes marks at once on screen, then natively; a failed write reloads. */
  const applyMarks = useCallback(
    (targets: StudioArtifact[], change: Parameters<typeof markArtifacts>[1]) => {
      setLibrary((current) => withMarks(current, targets, change));
      markArtifacts(targets, change).catch(() => {
        hapticNotify("error");
        refreshLibrary();
      });
    },
    [refreshLibrary],
  );

  /** Files picked in Photos or Files: each is brought in as an import, then
   * where it belongs. One that fails says why; the others go on. */
  const importFiles = useCallback(
    async (files: File[]) => {
      const usable = files.flatMap((file) => {
        const kind = assetKindOf(file);
        return kind ? [{ file, kind }] : [];
      });
      setImportError(
        usable.length < files.length
          ? t("Only pictures, clips and sounds can be brought in.")
          : null,
      );
      if (usable.length === 0) return;
      setImporting((count) => count + usable.length);
      for (const { file, kind } of usable) {
        try {
          const artifact = await importAssetFile(file, kind);
          await onImported?.(artifact);
        } catch (cause) {
          setImportError(messageFromError(cause));
        } finally {
          setImporting((count) => count - 1);
        }
      }
      hapticNotify("success");
      onChanged();
    },
    [onImported, onChanged],
  );

  const exitSelection = useCallback(() => {
    setSelecting(false);
    setSelected(new Set());
  }, []);

  const hiddenCount = useMemo(
    () => items.filter((item) => markOf(library, item)?.hidden).length,
    [items, library],
  );

  const visible = useMemo(
    () => visibleArtifacts(everything, library, { view, collectionId, query, projectId }),
    [everything, library, view, collectionId, query, projectId],
  );

  const groups = useMemo(() => {
    const buckets = new Map<string, StudioArtifact[]>();
    for (const item of visible) {
      const label = dayLabel(item.createdAt);
      const bucket = buckets.get(label);
      if (bucket) bucket.push(item);
      else buckets.set(label, [item]);
    }
    return [...buckets.entries()];
  }, [visible]);

  const selectedItems = useMemo(
    () => items.filter((item) => selected.has(item.path)),
    [items, selected],
  );

  const toggle = useCallback((path: string, on?: boolean) => {
    setSelected((current) => {
      const next = new Set(current);
      const want = on ?? !next.has(path);
      if (want) next.add(path);
      else next.delete(path);
      return next;
    });
  }, []);

  const removeItems = useCallback(
    async (targets: StudioArtifact[]) => {
      setBusy(true);
      for (const artifact of targets) {
        try {
          await deleteArtifact(artifact);
          evictArtifactDataUrl(artifact.path);
        } catch {
          // Left in place; the next listing reconciles with the disk.
        }
      }
      setBusy(false);
      hapticNotify("success");
      exitSelection();
      onChanged();
      refreshLibrary();
    },
    [exitSelection, onChanged, refreshLibrary],
  );

  // A pinch changes how many fit on a row, as in Photos. WebKit reports it as
  // a gesture with a scale; elsewhere the density button does the same.
  const gridRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const element = gridRef.current;
    if (!element) return;
    const onGestureStart = (event: Event) => event.preventDefault();
    const onGestureEnd = (event: Event) => {
      event.preventDefault();
      const scale = (event as Event & { scale?: number }).scale ?? 1;
      if (scale > 1.2) setColumns(columns - 1);
      else if (scale < 0.83) setColumns(columns + 1);
    };
    element.addEventListener("gesturestart", onGestureStart);
    element.addEventListener("gestureend", onGestureEnd);
    return () => {
      element.removeEventListener("gesturestart", onGestureStart);
      element.removeEventListener("gestureend", onGestureEnd);
    };
  }, [columns, setColumns]);

  // In selection, a sideways drag paints the selection across tiles; a mostly
  // vertical one still scrolls.
  const drag = useRef<{ x: number; y: number; on: boolean; active: boolean } | null>(null);
  const pathAt = (x: number, y: number) =>
    (document.elementFromPoint(x, y)?.closest("[data-gallery-path]") as HTMLElement | null)?.dataset
      .galleryPath;
  const dragHandlers = selecting
    ? {
        onTouchStart: (event: React.TouchEvent) => {
          const touch = event.touches[0];
          if (!touch || event.touches.length !== 1) return;
          const path = pathAt(touch.clientX, touch.clientY);
          drag.current = {
            x: touch.clientX,
            y: touch.clientY,
            on: path ? !selected.has(path) : true,
            active: false,
          };
        },
        onTouchMove: (event: React.TouchEvent) => {
          const state = drag.current;
          const touch = event.touches[0];
          if (!state || !touch) return;
          const dx = Math.abs(touch.clientX - state.x);
          const dy = Math.abs(touch.clientY - state.y);
          if (!state.active) {
            if (dx > 12 && dx > dy) {
              state.active = true;
              const first = pathAt(state.x, state.y);
              if (first) toggle(first, state.on);
            } else if (dy > 12) {
              drag.current = null;
            }
            return;
          }
          const path = pathAt(touch.clientX, touch.clientY);
          if (path) toggle(path, state.on);
        },
        onTouchEnd: () => {
          if (drag.current?.active) hapticSelection();
          drag.current = null;
        },
      }
    : {};

  const itemActions = (artifact: StudioArtifact): SheetAction[] => {
    const mark = markOf(library, artifact);
    const markable = canMark(artifact);
    const actions: SheetAction[] = [
      { label: t("Open"), onAction: () => onOpen(artifact, visible) },
    ];
    if (markable) {
      actions.push({
        label: mark?.favorite ? t("Remove from favorites") : t("Add to favorites"),
        onAction: () => applyMarks([artifact], { favorite: !mark?.favorite }),
      });
      actions.push({ label: t("Add to a collection"), onAction: () => setFiling([artifact]) });
    }
    if (isMobilePlatform()) {
      actions.push({
        label: t("Share"),
        onAction: () => void shareVersionFile(artifact.path).catch(() => hapticNotify("error")),
      });
      if (artifact.kind === "image" || artifact.kind === "video") {
        actions.push({
          label: t("Save to Photos"),
          onAction: () =>
            void saveToPhotos(artifact.path, artifact.kind === "video" ? "video" : "image")
              .then(() => flash(t("Saved to Photos")))
              .catch(() => hapticNotify("error")),
        });
      }
    }
    if (artifact.prompt?.trim()) {
      actions.push({
        label: t("Copy prompt"),
        onAction: () =>
          void writeText(artifact.prompt)
            .then(() => flash(t("Prompt copied")))
            .catch(() => undefined),
      });
      if (artifact.kind === "image" && onReusePrompt) {
        actions.push({ label: t("Reuse the prompt"), onAction: () => onReusePrompt(artifact) });
      }
    }
    if (artifact.kind === "video" && onContinueShot) {
      actions.push({ label: t("Continue this shot"), onAction: () => onContinueShot(artifact) });
    }
    if (artifact.kind === "image") {
      actions.push({ label: t("Touch up"), onAction: () => requestRetouch(artifact.id) });
      actions.push({ label: t("Compose"), onAction: () => requestCompose(artifact.id) });
    }
    if (markable) {
      actions.push({
        label: mark?.hidden ? t("Show again") : t("Hide"),
        onAction: () => applyMarks([artifact], { hidden: !mark?.hidden }),
      });
    }
    actions.push({
      label: t("Delete"),
      destructive: true,
      onAction: () => setConfirmDelete([artifact]),
    });
    return actions;
  };

  // A project's media offers what a creation needs, as on the desktop: what
  // came from outside, and what is 4K or larger.
  const tabs: { id: View; label: string }[] =
    projectId === undefined
      ? [
          { id: "all", label: t("All") },
          { id: "image", label: t("Images") },
          { id: "video", label: t("Videos") },
          { id: "audio", label: t("Audio") },
          { id: "favorites", label: t("Favorites") },
          { id: "collections", label: t("Collections") },
        ]
      : [
          { id: "all", label: t("All") },
          { id: "favorites", label: t("Favorites") },
          { id: "imported", label: t("Imported") },
          { id: "4k", label: t("4K") },
          { id: "image", label: t("Images") },
          { id: "video", label: t("Videos") },
          { id: "audio", label: t("Audio") },
          { id: "collections", label: t("Collections") },
        ];
  const openCollection = library.collections.find((entry) => entry.id === collectionId);
  const showingFolders = view === "collections" && !collectionId;

  const importInputElement = onImported ? (
    <input
      ref={importInput}
      type="file"
      accept={IMPORT_ACCEPT}
      multiple
      hidden
      onChange={(event) => {
        const files = [...(event.target.files ?? [])];
        event.target.value = "";
        void importFiles(files);
      }}
    />
  ) : null;
  // A round button beside the density one, so the search keeps its width;
  // the system's picker offers Photos, the camera and Files.
  const importButton = onImported ? (
    <button
      type="button"
      className="mobile-gallery-round mobile-gallery-import"
      aria-label={t("Import")}
      title={t("Import")}
      disabled={importing > 0}
      onClick={() => importInput.current?.click()}
    >
      {importing > 0 ? <Spinner /> : <IconPlusMedium size={18} aria-hidden />}
    </button>
  ) : null;
  const importStatus =
    importing > 0 || importError ? (
      <p
        className="mobile-gallery-notice mobile-gallery-import-status"
        role={importError ? "alert" : "status"}
      >
        {importing > 0
          ? importing === 1
            ? t("Bringing in 1 file")
            : t("Bringing in {count} files", { count: importing })
          : importError}
      </p>
    ) : null;

  if (items.length === 0 && pending.length === 0) {
    return projectId === undefined ? (
      <EmptyState
        icon={<IconCameraSparkle size={28} />}
        title={t("Nothing generated yet")}
        description={t("Images, videos and audio you make in Studio collect here, on this device.")}
      />
    ) : (
      <div className="mobile-gallery-empty-project">
        <EmptyState
          icon={<IconCameraSparkle size={28} />}
          title={t("Nothing in this project yet")}
          description={t(
            "What you make in this project lands here. You can also bring in photos, clips and sounds.",
          )}
        />
        {onImported ? (
          <button
            type="button"
            className="mobile-chip-button"
            disabled={importing > 0}
            onClick={() => importInput.current?.click()}
          >
            {t("Import")}
          </button>
        ) : null}
        {importInputElement}
        {importStatus}
      </div>
    );
  }

  return (
    <div className="mobile-gallery" data-selecting={selecting ? "true" : undefined}>
      <div className="mobile-gallery-bar">
        <label className="mobile-gallery-search">
          <IconMagnifyingGlass size={16} aria-hidden />
          <input
            type="search"
            value={query}
            placeholder={projectId === undefined ? t("Search the gallery") : t("Search media")}
            aria-label={projectId === undefined ? t("Search the gallery") : t("Search media")}
            onChange={(event) => setQuery(event.target.value)}
          />
        </label>
        <button
          type="button"
          className="mobile-gallery-round"
          aria-label={t("Items per row, {count}", { count: columns })}
          onClick={() => {
            hapticSelection();
            setColumns(columns >= MAX_COLUMNS ? MIN_COLUMNS : columns + 1);
          }}
        >
          <IconLayoutGrid1 size={18} aria-hidden />
        </button>
        {selecting ? null : importButton}
        {importInputElement}
        <button
          type="button"
          className="mobile-gallery-text-button"
          onClick={() => (selecting ? exitSelection() : setSelecting(true))}
        >
          {selecting ? t("Done") : t("Select")}
        </button>
      </div>
      {importStatus}
      <fieldset className="mobile-gallery-tabs" aria-label={t("Show")}>
        {tabs.map((tab) => (
          <button
            key={tab.id}
            type="button"
            aria-pressed={view === tab.id}
            className="mobile-gallery-tab"
            data-active={view === tab.id ? "true" : undefined}
            onClick={() => {
              hapticSelection();
              setView(tab.id);
              setCollectionId(null);
            }}
          >
            {tab.label}
          </button>
        ))}
      </fieldset>

      {view === "hidden" || openCollection ? (
        <div className="mobile-gallery-crumb">
          <button
            type="button"
            className="mobile-gallery-back"
            onClick={() => {
              if (openCollection) setCollectionId(null);
              else setView("all");
            }}
          >
            <IconChevronLeftMedium size={18} aria-hidden />
            {openCollection
              ? t("Collections")
              : projectId === undefined
                ? t("Gallery")
                : t("Media")}
          </button>
          <h3 className="mobile-gallery-crumb-title">
            {openCollection ? openCollection.name : t("Hidden")}
          </h3>
          {openCollection ? (
            <button
              type="button"
              className="mobile-gallery-text-button"
              onClick={() => setCollectionMenu(openCollection)}
            >
              {t("Edit")}
            </button>
          ) : (
            <span />
          )}
        </div>
      ) : null}

      {showingFolders ? (
        <div className="mobile-gallery-folders">
          <button
            type="button"
            className="mobile-gallery-folder mobile-gallery-folder-new"
            onClick={() => setNaming({ mode: "create" })}
          >
            <span className="mobile-gallery-folder-cover">
              <IconFolderAddRight size={26} aria-hidden />
            </span>
            <span className="mobile-gallery-folder-name">{t("New collection")}</span>
          </button>
          {library.collections.map((collection) => {
            const inside = items.filter(
              (item) =>
                markOf(library, item)?.collectionId === collection.id &&
                !markOf(library, item)?.hidden,
            );
            return (
              <FolderTile
                key={collection.id}
                collection={collection}
                cover={inside[0]}
                count={inside.length}
                onOpen={() => setCollectionId(collection.id)}
                onMenu={() => setCollectionMenu(collection)}
              />
            );
          })}
        </div>
      ) : (
        <div
          ref={gridRef}
          className="mobile-gallery-body"
          data-columns={columns}
          style={{ "--gallery-columns": columns } as CSSProperties}
          {...dragHandlers}
        >
          {pending.length > 0 && view === "all" && !query.trim() && !selecting ? (
            <section className="mobile-gallery-day" aria-label={t("In progress")}>
              <h3 className="mobile-gallery-day-title">{t("In progress")}</h3>
              <div className="mobile-gallery-grid">
                {pending.map((entry) => (
                  <span key={entry.key} className="mobile-gallery-tile stage-pending">
                    <span className="mobile-studio-pending-label">{t("Rendering")}</span>
                    {entry.label?.trim() ? (
                      <span className="mobile-gallery-pending-prompt" aria-hidden>
                        {entry.label}
                      </span>
                    ) : null}
                  </span>
                ))}
              </div>
            </section>
          ) : null}
          {visible.length === 0 ? (
            <p className="mobile-gallery-empty">
              {query.trim()
                ? t("Nothing matches that search.")
                : view === "favorites"
                  ? t("Press and hold an item to add it to your favorites.")
                  : openCollection
                    ? t("This collection is empty. Press and hold an item to add it here.")
                    : filedOutOfView(items, library, view)
                      ? t("Everything here is in a collection. Open Collections, or search.")
                      : t("Nothing here yet.")}
            </p>
          ) : (
            groups.map(([label, group]) => (
              <section key={label} className="mobile-gallery-day">
                <h3 className="mobile-gallery-day-title">{label}</h3>
                <div className="mobile-gallery-grid">
                  {group.map((item) => (
                    <GalleryTile
                      key={item.path}
                      artifact={item}
                      feed={columns === 1}
                      favorite={Boolean(markOf(library, item)?.favorite)}
                      selecting={selecting}
                      selected={selected.has(item.path)}
                      arrived={arrived.has(item.id)}
                      onArrived={() => settle(item.id)}
                      onTap={() => (selecting ? toggle(item.path) : onOpen(item, visible))}
                      onHold={() => {
                        if (selecting) toggle(item.path);
                        else setMenuFor(item);
                      }}
                    />
                  ))}
                </div>
              </section>
            ))
          )}
          {view !== "hidden" && hiddenCount > 0 && !selecting ? (
            <button
              type="button"
              className="mobile-gallery-hidden-entry"
              onClick={() => {
                setView("hidden");
                setCollectionId(null);
              }}
            >
              <IconEyeSlash size={16} aria-hidden />
              {hiddenCount === 1
                ? t("1 hidden item")
                : t("{count} hidden items", { count: hiddenCount })}
            </button>
          ) : null}
        </div>
      )}

      {notice ? (
        <p className="mobile-gallery-notice" role="status">
          {notice}
        </p>
      ) : null}

      {selecting ? (
        <div className="mobile-gallery-select-bar">
          <span className="mobile-gallery-select-count">
            {selected.size === 0
              ? t("Select items")
              : selected.size === 1
                ? t("1 selected")
                : t("{size} selected", { size: selected.size })}
          </span>
          <div className="mobile-gallery-select-actions">
            <SelectAction
              label={t("Add to a collection")}
              icon={<IconFolder1 size={20} aria-hidden />}
              disabled={selectedItems.length === 0}
              onAction={() => setFiling(selectedItems)}
            />
            <SelectAction
              label={t("Add to favorites")}
              icon={<IconHeart size={20} aria-hidden />}
              disabled={selectedItems.length === 0}
              onAction={() => {
                applyMarks(selectedItems, { favorite: true });
                flash(t("Added to favorites"));
                exitSelection();
              }}
            />
            <SelectAction
              label={view === "hidden" ? t("Show again") : t("Hide")}
              icon={<IconEyeSlash size={20} aria-hidden />}
              disabled={selectedItems.length === 0}
              onAction={() => {
                applyMarks(selectedItems, { hidden: view !== "hidden" });
                exitSelection();
              }}
            />
            {isMobilePlatform() && selectedItems.length === 1 ? (
              <SelectAction
                label={t("Share")}
                icon={<IconShareOs size={20} aria-hidden />}
                onAction={() =>
                  void shareVersionFile(selectedItems[0].path).catch(() => hapticNotify("error"))
                }
              />
            ) : null}
            <SelectAction
              label={t("Delete")}
              icon={busy ? <Spinner /> : <IconTrashCan size={20} aria-hidden />}
              destructive
              disabled={selectedItems.length === 0 || busy}
              onAction={() => setConfirmDelete(selectedItems)}
            />
          </div>
        </div>
      ) : null}

      {menuFor ? (
        <Portal>
          <ActionSheet
            title={menuFor.prompt?.trim().slice(0, 80) || kindName(menuFor.kind)}
            subtitle={[menuFor.model, formatNoteTime(new Date(menuFor.createdAt).toISOString())]
              .filter(Boolean)
              .join(" · ")}
            actions={itemActions(menuFor)}
            closeLabel={t("Cancel")}
            onClose={() => setMenuFor(null)}
          />
        </Portal>
      ) : null}

      {filing ? (
        <Portal>
          <OptionSheet
            title={t("Add to a collection")}
            options={[
              ...library.collections.map((collection) => ({
                value: collection.id,
                label: collection.name,
              })),
              { value: "__new", label: t("New collection") },
              ...(filing.some((item) => markOf(library, item)?.collectionId)
                ? [{ value: "__none", label: t("Take out of its collection") }]
                : []),
            ]}
            selected={filing.length === 1 ? (markOf(library, filing[0])?.collectionId ?? "") : ""}
            onSelect={(value) => {
              const targets = filing;
              setFiling(null);
              if (value === "__new") {
                setNaming({ mode: "create", files: targets });
                return;
              }
              applyMarks(targets, { collectionId: value === "__none" ? null : value });
              hapticNotify("success");
              exitSelection();
            }}
            onClose={() => setFiling(null)}
          />
        </Portal>
      ) : null}

      {naming ? (
        <NameSheet
          title={naming.mode === "create" ? t("New collection") : t("Rename collection")}
          label={t("Collection name")}
          initialValue={naming.mode === "rename" ? naming.collection.name : ""}
          confirmLabel={naming.mode === "create" ? t("Create") : t("Rename")}
          onClose={() => setNaming(null)}
          onSubmit={(name) => {
            const current = naming;
            setNaming(null);
            const write =
              current.mode === "create"
                ? saveCollection(name)
                : saveCollection(name, current.collection.id);
            write
              .then((collection) => {
                if (current.mode === "create" && current.files?.length) {
                  applyMarks(current.files, { collectionId: collection.id });
                  exitSelection();
                }
                refreshLibrary();
                hapticNotify("success");
              })
              .catch(() => hapticNotify("error"));
          }}
        />
      ) : null}

      {collectionMenu ? (
        <Portal>
          <ActionSheet
            title={collectionMenu.name}
            actions={[
              {
                label: t("Rename"),
                onAction: () => setNaming({ mode: "rename", collection: collectionMenu }),
              },
              {
                label: t("Delete the collection"),
                destructive: true,
                onAction: () => {
                  const target = collectionMenu;
                  deleteCollection(target.id)
                    .then(() => {
                      if (collectionId === target.id) setCollectionId(null);
                      refreshLibrary();
                      flash(t("Collection deleted. Its items are still in the gallery."));
                    })
                    .catch(() => hapticNotify("error"));
                },
              },
            ]}
            closeLabel={t("Cancel")}
            onClose={() => setCollectionMenu(null)}
          />
        </Portal>
      ) : null}

      {confirmDelete ? (
        <Portal>
          <ActionSheet
            title={
              confirmDelete.length === 1
                ? t("Delete this item?")
                : t("Delete {count} items?", { count: confirmDelete.length })
            }
            subtitle={t("They are deleted from this device and from your other synced devices.")}
            actions={[
              {
                label:
                  confirmDelete.length === 1
                    ? t("Delete")
                    : t("Delete ({count})", { count: confirmDelete.length }),
                destructive: true,
                onAction: () => void removeItems(confirmDelete),
              },
            ]}
            closeLabel={t("Cancel")}
            onClose={() => setConfirmDelete(null)}
          />
        </Portal>
      ) : null}
    </div>
  );
}

function kindName(kind: ArtifactKind): string {
  const names: Record<ArtifactKind, string> = {
    image: t("Image"),
    video: t("Video"),
    music: t("Music"),
    speech: t("Speech"),
    sfx: t("Effect"),
  };
  return names[kind];
}

function SelectAction({
  label,
  icon,
  onAction,
  disabled,
  destructive,
}: {
  label: string;
  icon: ReactNode;
  onAction: () => void;
  disabled?: boolean;
  destructive?: boolean;
}) {
  return (
    <button
      type="button"
      className="mobile-gallery-select-action"
      data-destructive={destructive ? "true" : undefined}
      aria-label={label}
      title={label}
      disabled={disabled}
      onClick={onAction}
    >
      {icon}
    </button>
  );
}

/** Starts work for a tile only once it comes near the screen: a gallery of
 * two hundred items mounts its rows, not two hundred decodes. */
function useNearScreen<T extends Element>(): [React.RefObject<T>, boolean] {
  const ref = useRef<T>(null);
  const [near, setNear] = useState(false);
  useEffect(() => {
    const element = ref.current;
    if (!element || near) return;
    if (typeof IntersectionObserver === "undefined") {
      setNear(true);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          setNear(true);
          observer.disconnect();
        }
      },
      { rootMargin: "600px 0px" },
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, [near]);
  return [ref, near];
}

function GalleryTile({
  artifact,
  feed,
  favorite,
  selecting,
  selected,
  arrived,
  onArrived,
  onTap,
  onHold,
}: {
  artifact: StudioArtifact;
  /** One per row: the tile keeps the item's own shape and shows its prompt. */
  feed: boolean;
  favorite: boolean;
  selecting: boolean;
  selected: boolean;
  /** Just landed: it rises into place once (lib/studio/arrival.ts). */
  arrived?: boolean;
  onArrived?: () => void;
  onTap: () => void;
  onHold: () => void;
}) {
  const [ref, near] = useNearScreen<HTMLButtonElement>();
  const press = useLongPress(onHold);
  const audio = AUDIO_KINDS.includes(artifact.kind);
  // A filed poster that is not there any more (a cleaned folder, a failed
  // rename) sends the tile back to making one.
  const [posterGone, setPosterGone] = useState(false);
  const subject = posterGone ? { ...artifact, posterVersion: undefined } : artifact;
  const thumbnail = useArtifactThumbnail(near && !audio ? subject : null);
  const shape = useTrackShape(near && audio ? artifact : null);
  const seconds =
    (artifact.durationMs ? artifact.durationMs / 1000 : undefined) ??
    thumbnail?.durationSeconds ??
    (shape?.durationMs ? shape.durationMs / 1000 : undefined);
  const length = seconds && seconds > 0 ? formatClipLength(seconds) : "";
  const fourK = Math.max(artifact.width ?? 0, artifact.height ?? 0) >= 3800;
  const ratio =
    feed && artifact.width && artifact.height
      ? `${artifact.width} / ${artifact.height}`
      : undefined;

  return (
    <div
      className="mobile-gallery-item"
      data-feed={feed ? "true" : undefined}
      data-arrived={arrived ? "true" : undefined}
      onAnimationEnd={
        arrived
          ? (event) => {
              if (event.target === event.currentTarget) onArrived?.();
            }
          : undefined
      }
    >
      <button
        ref={ref}
        type="button"
        className="mobile-gallery-tile"
        data-gallery-path={artifact.path}
        data-kind={audio ? "audio" : artifact.kind}
        data-selected={selected ? "true" : undefined}
        style={ratio ? ({ aspectRatio: ratio } as CSSProperties) : undefined}
        aria-label={artifact.prompt?.trim() || kindName(artifact.kind)}
        aria-description={favorite ? t("Favorite") : undefined}
        aria-pressed={selecting ? selected : undefined}
        {...press.handlers}
        onClick={() => {
          if (press.consumed()) return;
          onTap();
        }}
      >
        {audio ? (
          <AudioArt artifact={artifact} peaks={shape?.peaks} />
        ) : thumbnail?.kind === "still" ? (
          <img
            src={thumbnail.src}
            alt=""
            draggable={false}
            loading="lazy"
            decoding="async"
            onError={() => {
              if (!posterGone && artifact.posterVersion) setPosterGone(true);
            }}
          />
        ) : thumbnail?.kind === "media" ? (
          <span className="mobile-gallery-tile-fallback" aria-hidden>
            <IconPlay size={18} />
          </span>
        ) : (
          <span className="mobile-gallery-tile-loading" aria-hidden />
        )}
        {artifact.kind === "video" ? (
          <span className="mobile-gallery-badge" aria-hidden>
            <IconPlay size={10} />
            {length}
          </span>
        ) : null}
        {fourK ? (
          <span className="mobile-gallery-badge mobile-gallery-badge-top" aria-hidden>
            4K
          </span>
        ) : null}
        {favorite ? (
          <span className="mobile-gallery-favorite" aria-hidden>
            <IconHeartFilled size={13} />
          </span>
        ) : null}
        {selecting ? (
          <span
            className="mobile-gallery-check"
            data-on={selected ? "true" : undefined}
            aria-hidden
          >
            {selected ? <IconCheckmark1Small size={14} /> : null}
          </span>
        ) : null}
      </button>
      {feed ? (
        <span className="mobile-gallery-caption">
          {artifact.prompt?.trim() ? (
            <span className="mobile-gallery-caption-prompt">{artifact.prompt}</span>
          ) : null}
          <span className="mobile-gallery-caption-meta">
            {[artifact.model, formatNoteTime(new Date(artifact.createdAt).toISOString())]
              .filter(Boolean)
              .join(" · ")}
          </span>
        </span>
      ) : null}
    </div>
  );
}

/** A track drawn as what it is: its kind, its length, and the shape of its
 * sound, on a ground tinted by the file itself so no two look alike. */
function AudioArt({ artifact, peaks }: { artifact: StudioArtifact; peaks?: number[] }) {
  const seed = darkroomSeed(artifact.path);
  const bars = useMemo(
    () => (peaks && peaks.length > 0 ? peaks : darkroomWave(artifact.path, 32)),
    [peaks, artifact.path],
  );
  const Icon =
    artifact.kind === "speech" ? IconMicrophone : artifact.kind === "sfx" ? IconSoundFx : IconAudio;
  return (
    <span
      className="mobile-gallery-audio"
      style={
        {
          "--audio-hue-a": seed.hueA,
          "--audio-hue-b": seed.hueB,
        } as CSSProperties
      }
      aria-hidden
    >
      <span className="mobile-gallery-audio-kind">
        <Icon size={14} />
      </span>
      <span className="mobile-gallery-audio-wave" data-measured={peaks ? "true" : undefined}>
        {bars.map((height, index) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: a bar's position is its identity
          <span key={index} style={{ "--bar": `${Math.max(0.06, height)}` } as CSSProperties} />
        ))}
      </span>
      {artifact.prompt?.trim() ? (
        <span className="mobile-gallery-audio-title">{artifact.prompt.trim()}</span>
      ) : null}
    </span>
  );
}

function FolderTile({
  collection,
  cover,
  count,
  onOpen,
  onMenu,
}: {
  collection: StudioCollection;
  cover?: StudioArtifact;
  count: number;
  onOpen: () => void;
  onMenu: () => void;
}) {
  const press = useLongPress(onMenu);
  const [ref, near] = useNearScreen<HTMLButtonElement>();
  const visual = cover && (cover.kind === "image" || cover.kind === "video") ? cover : null;
  const thumbnail = useArtifactThumbnail(near ? visual : null);
  return (
    <button
      ref={ref}
      type="button"
      className="mobile-gallery-folder"
      {...press.handlers}
      onClick={() => {
        if (press.consumed()) return;
        onOpen();
      }}
    >
      <span className="mobile-gallery-folder-cover">
        {thumbnail?.kind === "still" ? (
          <img src={thumbnail.src} alt="" draggable={false} />
        ) : (
          <IconFolder1 size={26} aria-hidden />
        )}
      </span>
      <span className="mobile-gallery-folder-name">{collection.name}</span>
      <span className="mobile-gallery-folder-count">
        {count === 1 ? t("1 item") : t("{count} items", { count })}
      </span>
    </button>
  );
}
