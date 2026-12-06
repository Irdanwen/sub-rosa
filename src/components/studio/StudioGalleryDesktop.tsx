// The desktop gallery: everything the Studio made, in one place, organised
// the way the phone organises it. Collections, favourites and hidden items
// are the synchronised marks of ADR-0073, so a file filed on one device is
// filed on the other; what each view shows comes from
// lib/studio/gallery-view.ts, which the phone's gallery uses too.
//
// Given a project, the same grid is that project's media (ADR-0170): only
// its files, the views a creation needs (imported, 4K), and the renders
// still on their way as tiles of their own.

import { workflowFileFor } from "../../lib/studio/workflow/embed";
import { requestOpenWorkflow } from "../../lib/studio/workflow/open";
import { IconHeart as IconHeartFilled } from "central-icons-filled/IconHeart";
import { IconPlay } from "central-icons-filled/IconPlay";
import { IconArrowDownCircle } from "central-icons/IconArrowDownCircle";
import { IconAudio } from "central-icons/IconAudio";
import { IconChevronLeftMedium } from "central-icons/IconChevronLeftMedium";
import { IconFolder1 } from "central-icons/IconFolder1";
import { IconFolderAddRight } from "central-icons/IconFolderAddRight";
import { IconHeart } from "central-icons/IconHeart";
import { IconMagnifyingGlass } from "central-icons/IconMagnifyingGlass";
import { IconPlusMedium } from "central-icons/IconPlusMedium";
import { IconTrashCanSimple } from "central-icons/IconTrashCanSimple";
import { IconArrowUpCircle } from "central-icons/IconArrowUpCircle";
import {
  type DragEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useArtifactThumbnail } from "../../lib/artifact-media";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";
import { ErrorMessage } from "../ui/ErrorMessage";
import {
  artifactSrc,
  deleteArtifact,
  exportArtifact,
  listArtifacts,
} from "../../lib/studio/artifacts";
import {
  AUDIO_KINDS,
  type GalleryView,
  groupByDay,
  inProject,
  visibleArtifacts,
} from "../../lib/studio/gallery-view";
import { STUDIO_IMAGE_RECOVERED_EVENT } from "../../lib/studio/image-job-recovery";
import { assetKindOf, importAssetFile } from "../../lib/studio/import-asset";
import { STUDIO_MEDIA_CHANGED_EVENT } from "../../lib/studio/creation-place";
import { MONTAGE_ARTIFACT_MIME } from "../../lib/studio/editor/montage";
import { announceArrival, arrivals, reducedMotion } from "../../lib/studio/arrival";

/** How long a landed card keeps its mark: its fade, with room to start. */
const ARRIVAL_MARK_MS = 1000;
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
} from "../../lib/studio/library";
import type { StudioArtifact } from "../../lib/studio/types";
import { ConfirmDialog } from "../ui/ConfirmDialog";
import { Dialog } from "../ui/Dialog";
import { EmptyState } from "../ui/EmptyState";
import { SegmentedControl } from "../ui/SegmentedControl";
import { MediaViewer } from "./MediaViewer";
import "./studio-gallery.css";

type Change = { favorite?: boolean; hidden?: boolean; collectionId?: string | null };

/** The files a person may bring in: what the Studio's inputs accept. */
const IMPORT_ACCEPT =
  "image/png,image/jpeg,image/webp,image/gif,video/mp4,video/quicktime,video/webm,audio/*";

export function StudioGalleryDesktop({
  projectId,
  live,
  onImported,
  onAddToTimeline,
}: {
  /** A project's media rather than the whole gallery. `null` is a project
   * its first render has not made yet: it holds nothing. */
  projectId?: string | null;
  /** Tiles of the renders still on their way, drawn first. */
  live?: ReactNode;
  /** Files a file brought in where it belongs (the project). */
  onImported?: (artifact: StudioArtifact) => Promise<void>;
  /** Beside a project's timeline: a file is added to the cut, by its button
   * or by dragging it onto a track. */
  onAddToTimeline?: (artifact: StudioArtifact) => void;
} = {}) {
  const scoped = projectId !== undefined;
  const [items, setItems] = useState<StudioArtifact[] | null>(null);
  const [library, setLibrary] = useState<StudioLibrary>(EMPTY_LIBRARY);
  const [view, setView] = useState<GalleryView>("all");
  const [collectionId, setCollectionId] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [opened, setOpened] = useState<string>();
  /** The files the viewer steps through, fixed when it opens: hiding or
   * unfavouriting one from inside must not pull it out from under the
   * viewer. */
  const [viewerIds, setViewerIds] = useState<string[]>([]);
  const [filing, setFiling] = useState<StudioArtifact>();
  const [removing, setRemoving] = useState<StudioArtifact>();
  const [naming, setNaming] = useState<{ collection?: StudioCollection } | null>(null);
  const [deletingFolder, setDeletingFolder] = useState<StudioCollection>();
  const [error, setError] = useState("");
  /** Select mode: the files picked for one action on all of them. */
  const [selecting, setSelecting] = useState(false);
  const [selected, setSelected] = useState<ReadonlySet<string>>(() => new Set());
  const [filingMany, setFilingMany] = useState<StudioArtifact[]>();
  const [removingMany, setRemovingMany] = useState<StudioArtifact[]>();
  const [importing, setImporting] = useState(0);
  const [dropping, setDropping] = useState(false);
  const importInput = useRef<HTMLInputElement>(null);

  // What the media read last, so a render that lands is told from what was
  // there: it fades in once and the chime says so (lib/studio/arrival.ts).
  const seen = useRef<Set<string> | undefined>(undefined);
  const [arrived, setArrived] = useState<ReadonlySet<string>>(() => new Set());
  const scopeRef = useRef(projectId);
  scopeRef.current = projectId;
  const reading = useRef(0);
  const reload = useCallback(async () => {
    const read = ++reading.current;
    const [entries, marks] = await Promise.all([
      listArtifacts(),
      loadLibrary().catch(() => EMPTY_LIBRARY),
    ]);
    // A slower, older read never overwrites a newer one (nor replays it).
    if (read !== reading.current) return;
    // What this media holds: a project's files, or every file. A file not
    // filed yet is not seen yet, so it still arrives when it is filed.
    const scopeId = scopeRef.current;
    const held = entries.filter(
      (entry) => scopeId === undefined || (scopeId !== null && inProject(entry, scopeId)),
    );
    const landed = arrivals(seen.current, held);
    seen.current = new Set(held.map((entry) => entry.id));
    setItems(entries);
    setLibrary(marks);
    if (landed.length) {
      announceArrival();
      if (!reducedMotion()) {
        setArrived((current) => new Set([...current, ...landed]));
        // The mark lasts the fade: a card not on screen now does not fade in
        // later, out of context.
        window.setTimeout(
          () =>
            setArrived((current) => {
              const next = new Set(current);
              for (const id of landed) next.delete(id);
              return next;
            }),
          ARRIVAL_MARK_MS,
        );
      }
    }
  }, []);
  useEffect(() => {
    void reload().catch((cause) => {
      setItems([]);
      setError(messageFromError(cause));
    });
    const onRecovered = () => void reload().catch(() => undefined);
    window.addEventListener(STUDIO_IMAGE_RECOVERED_EVENT, onRecovered);
    window.addEventListener(STUDIO_MEDIA_CHANGED_EVENT, onRecovered);
    return () => {
      window.removeEventListener(STUDIO_IMAGE_RECOVERED_EVENT, onRecovered);
      window.removeEventListener(STUDIO_MEDIA_CHANGED_EVENT, onRecovered);
    };
  }, [reload]);

  const visible = useMemo(
    () => visibleArtifacts(items ?? [], library, { view, collectionId, query, projectId }),
    [items, library, view, collectionId, query, projectId],
  );
  // What is in scope at all, for the collections' counts and covers.
  const scope = useMemo(
    () =>
      projectId === undefined
        ? (items ?? [])
        : projectId === null
          ? []
          : (items ?? []).filter((item) => inProject(item, projectId)),
    [items, projectId],
  );
  const groups = useMemo(() => groupByDay(visible), [visible]);
  const openFolder = library.collections.find((folder) => folder.id === collectionId);

  // The grid answers at once; the native write catches up, and a failure puts
  // the marks back the way the store has them.
  const mark = useCallback((artifacts: StudioArtifact[], change: Change) => {
    setLibrary((current) => withMarks(current, artifacts, change));
    markArtifacts(artifacts, change).catch((cause) => {
      setError(messageFromError(cause));
      void loadLibrary()
        .then(setLibrary)
        .catch(() => undefined);
    });
  }, []);

  const remove = useCallback(
    async (artifact: StudioArtifact) => {
      await deleteArtifact(artifact);
      setOpened((current) => (current === artifact.id ? undefined : current));
      await reload();
    },
    [reload],
  );

  /** Files dropped or picked: each is brought in as an import, then where
   * it belongs (the project). One that fails says why; the others go on. */
  const importFiles = useCallback(
    async (files: File[]) => {
      const usable = files.flatMap((file) => {
        const kind = assetKindOf(file);
        return kind ? [{ file, kind }] : [];
      });
      if (usable.length < files.length) {
        setError(t("Only pictures, clips and sounds can be brought in."));
      }
      if (usable.length === 0) return;
      setImporting((count) => count + usable.length);
      for (const { file, kind } of usable) {
        try {
          const artifact = await importAssetFile(file, kind);
          await onImported?.(artifact);
        } catch (cause) {
          setError(messageFromError(cause));
        } finally {
          setImporting((count) => count - 1);
        }
      }
      await reload().catch(() => undefined);
    },
    [onImported, reload],
  );
  const onDrop = (event: DragEvent<HTMLElement>) => {
    if (!event.dataTransfer.types.includes("Files")) return;
    event.preventDefault();
    setDropping(false);
    void importFiles([...event.dataTransfer.files]);
  };

  const toggleSelected = (id: string) =>
    setSelected((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  const endSelecting = () => {
    setSelecting(false);
    setSelected(new Set());
  };
  const chosen = (items ?? []).filter((item) => selected.has(item.id));
  const chosenMarkable = chosen.filter(canMark);

  const choose = (next: GalleryView) => {
    setView(next);
    setCollectionId(null);
    // A selection is of what was in view: a file out of sight is never
    // deleted along with the ones the person can see.
    setSelected(new Set());
  };

  if (items === null) return <div className="studio-gallery" aria-busy="true" />;

  /** A copy that opens its workflow again when dropped on the library. */
  const saveWithWorkflow = async (artifact: StudioArtifact) => {
    if (artifact.origin?.surface !== "workflow") return;
    try {
      const workflow = await workflowFileFor(artifact.origin);
      if (!workflow) {
        setOpened(undefined);
        setError(t("The workflow that made this file is no longer here."));
        return;
      }
      await exportArtifact(artifact, { workflow });
    } catch (cause) {
      // The viewer covers the gallery's error line: close it to show why.
      setOpened(undefined);
      setError(messageFromError(cause));
    }
  };

  const actionsFor = (artifact: StudioArtifact) => {
    const current = markOf(library, artifact);
    const markable = canMark(artifact);
    return (
      <>
        {artifact.origin?.surface === "workflow" ? (
          <button
            type="button"
            onClick={() => {
              const workflowId =
                artifact.origin?.surface === "workflow" ? artifact.origin.workflowId : "";
              setOpened(undefined);
              requestOpenWorkflow(workflowId);
            }}
          >
            {t("Open the workflow that made it")}
          </button>
        ) : null}
        {markable ? (
          <button type="button" onClick={() => mark([artifact], { favorite: !current?.favorite })}>
            {current?.favorite ? t("Remove from favorites") : t("Add to favorites")}
          </button>
        ) : null}
        {markable ? (
          <button
            type="button"
            onClick={() => {
              // The viewer sits above every dialog; close it first.
              setOpened(undefined);
              setFiling(artifact);
            }}
          >
            {t("Add to a collection")}
          </button>
        ) : null}
        {/* A project's media has no hidden view to bring a file back from. */}
        {markable && !scoped ? (
          <button type="button" onClick={() => mark([artifact], { hidden: !current?.hidden })}>
            {current?.hidden ? t("Show again") : t("Hide")}
          </button>
        ) : null}
        <button type="button" onClick={() => void exportArtifact(artifact)}>
          {t("Save a copy")}
        </button>
        {artifact.origin?.surface === "workflow" &&
        (artifact.kind === "image" || artifact.kind === "video") ? (
          <button
            type="button"
            title={t(
              "The copy carries every step, prompt and setting of the workflow. Drop it on the workflow library to open the workflow again.",
            )}
            onClick={() => void saveWithWorkflow(artifact)}
          >
            {t("Save a copy with its workflow")}
          </button>
        ) : null}
        <button
          type="button"
          onClick={() => {
            setOpened(undefined);
            setRemoving(artifact);
          }}
        >
          {t("Delete")}
        </button>
      </>
    );
  };

  const counts = (folder: StudioCollection) =>
    scope.filter((item) => {
      const found = markOf(library, item);
      return found?.collectionId === folder.id && !found.hidden;
    });

  const views: { value: GalleryView; label: string }[] = scoped
    ? [
        { value: "all", label: t("All") },
        { value: "favorites", label: t("Favorites") },
        { value: "imported", label: t("Imported") },
        { value: "4k", label: t("4K") },
        { value: "image", label: t("Images") },
        { value: "video", label: t("Videos") },
        { value: "audio", label: t("Audio") },
        { value: "collections", label: t("Collections") },
      ]
    : [
        { value: "all", label: t("All") },
        { value: "image", label: t("Images") },
        { value: "video", label: t("Videos") },
        { value: "audio", label: t("Audio") },
        { value: "favorites", label: t("Favorites") },
        { value: "collections", label: t("Collections") },
        { value: "hidden", label: t("Hidden") },
      ];
  const searchLabel = scoped ? t("Search the media") : t("Search the gallery");

  return (
    <section
      className="studio-gallery"
      aria-label={scoped ? t("Project media") : t("Gallery")}
      data-dropping={dropping ? "true" : undefined}
      onDragOver={(event) => {
        if (!event.dataTransfer.types.includes("Files")) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = "copy";
        setDropping(true);
      }}
      onDragLeave={(event) => {
        if (event.currentTarget.contains(event.relatedTarget as Node | null)) return;
        setDropping(false);
      }}
      onDrop={onDrop}
      onKeyDown={(event) => {
        if (event.key === "Escape" && selecting && !event.defaultPrevented) {
          event.preventDefault();
          endSelecting();
        }
      }}
    >
      <div className="studio-gallery-bar">
        <SegmentedControl
          value={view}
          onValueChange={choose}
          aria-label={scoped ? t("Media view") : t("Gallery view")}
          options={views}
        />
        <div className="studio-gallery-tools">
          <label className="studio-gallery-search">
            <IconMagnifyingGlass size={14} aria-hidden />
            <input
              type="search"
              value={query}
              placeholder={searchLabel}
              aria-label={searchLabel}
              onChange={(event) => {
                setQuery(event.currentTarget.value);
                setSelected(new Set());
              }}
            />
          </label>
          <button
            type="button"
            className="btn btn-secondary"
            aria-pressed={selecting}
            onClick={() => (selecting ? endSelecting() : setSelecting(true))}
          >
            {selecting ? t("Done") : t("Select")}
          </button>
          <button
            type="button"
            className="btn btn-secondary"
            onClick={() => importInput.current?.click()}
          >
            <IconArrowUpCircle size={14} aria-hidden />
            {t("Import")}
          </button>
          <input
            ref={importInput}
            type="file"
            multiple
            hidden
            accept={IMPORT_ACCEPT}
            onChange={(event) => {
              const files = [...(event.currentTarget.files ?? [])];
              event.currentTarget.value = "";
              void importFiles(files);
            }}
          />
        </div>
      </div>
      {selecting ? (
        <div className="studio-gallery-selection" role="toolbar" aria-label={t("Selection")}>
          <span role="status">
            {chosen.length === 1
              ? t("1 selected")
              : t("{count} selected", { count: chosen.length })}
          </span>
          <button
            type="button"
            className="btn btn-ghost"
            disabled={chosenMarkable.length === 0}
            onClick={() => mark(chosenMarkable, { favorite: true })}
          >
            {t("Add to favorites")}
          </button>
          <button
            type="button"
            className="btn btn-ghost"
            disabled={chosenMarkable.length === 0}
            onClick={() => setFilingMany(chosenMarkable)}
          >
            {t("Add to a collection")}
          </button>
          {scoped ? null : (
            <button
              type="button"
              className="btn btn-ghost"
              disabled={chosenMarkable.length === 0}
              onClick={() => {
                mark(chosenMarkable, { hidden: true });
                endSelecting();
              }}
            >
              {t("Hide")}
            </button>
          )}
          <button
            type="button"
            className="btn btn-ghost"
            disabled={chosen.length === 0}
            onClick={() => setRemovingMany(chosen)}
          >
            {t("Delete")}
          </button>
        </div>
      ) : null}
      {importing > 0 ? (
        <p className="studio-gallery-note" role="status">
          {importing === 1
            ? t("Bringing in 1 file")
            : t("Bringing in {count} files", { count: importing })}
        </p>
      ) : null}
      {error ? <ErrorMessage>{error}</ErrorMessage> : null}

      {view === "collections" && !collectionId ? (
        <div className="studio-gallery-folders">
          <button
            type="button"
            className="studio-gallery-folder studio-gallery-folder-new"
            onClick={() => setNaming({})}
          >
            <IconPlusMedium size={18} aria-hidden />
            <span>{t("New collection")}</span>
          </button>
          {library.collections.map((folder) => (
            <FolderCard
              key={folder.id}
              folder={folder}
              items={counts(folder)}
              onOpen={() => setCollectionId(folder.id)}
            />
          ))}
        </div>
      ) : (
        <>
          {openFolder ? (
            <div className="studio-gallery-folder-head">
              <button type="button" className="btn btn-ghost" onClick={() => setCollectionId(null)}>
                <IconChevronLeftMedium size={14} aria-hidden />
                {t("Collections")}
              </button>
              <h2>{openFolder.name}</h2>
              <button
                type="button"
                className="btn btn-ghost"
                onClick={() => setNaming({ collection: openFolder })}
              >
                {t("Rename collection")}
              </button>
              <button
                type="button"
                className="btn btn-ghost"
                onClick={() => setDeletingFolder(openFolder)}
              >
                {t("Delete the collection")}
              </button>
            </div>
          ) : null}
          {live && !openFolder ? (
            <section className="studio-gallery-day" aria-label={t("Rendering")}>
              <h3>{t("Rendering")}</h3>
              <div className="studio-gallery-grid">{live}</div>
            </section>
          ) : null}
          {visible.length === 0 && live ? null : visible.length === 0 ? (
            <EmptyState
              icon={<IconFolder1 size={28} />}
              title={
                scoped && scope.length === 0
                  ? t("Nothing in this project yet")
                  : items.length === 0
                    ? t("Nothing generated yet")
                    : query.trim()
                      ? t("Nothing matches that search.")
                      : t("Nothing here yet.")
              }
              description={
                scoped && scope.length === 0
                  ? onAddToTimeline
                    ? t(
                        "What you make in Create lands here. Drop pictures, clips or sounds to bring them in.",
                      )
                    : t(
                        "What you make on the left lands here. Drop pictures, clips or sounds to bring them in.",
                      )
                  : items.length === 0
                    ? t("Images, videos and audio you make in Studio collect here, on this device.")
                    : undefined
              }
            />
          ) : (
            groups.map(([day, dayItems]) => (
              <section key={day} className="studio-gallery-day" aria-label={day}>
                <h3>{day}</h3>
                <div className="studio-gallery-grid">
                  {dayItems.map((artifact) => (
                    <GalleryCard
                      key={artifact.id}
                      artifact={artifact}
                      favorite={Boolean(markOf(library, artifact)?.favorite)}
                      markable={canMark(artifact)}
                      selected={selecting ? selected.has(artifact.id) : undefined}
                      onOpen={() => {
                        if (selecting) {
                          toggleSelected(artifact.id);
                          return;
                        }
                        setViewerIds(visible.map((item) => item.id));
                        setOpened(artifact.id);
                      }}
                      onFavorite={() =>
                        mark([artifact], { favorite: !markOf(library, artifact)?.favorite })
                      }
                      onFile={() => setFiling(artifact)}
                      onExport={() => void exportArtifact(artifact)}
                      onDelete={() => setRemoving(artifact)}
                      onAdd={onAddToTimeline ? () => onAddToTimeline(artifact) : undefined}
                      arrived={arrived.has(artifact.id)}
                      onArrived={() =>
                        setArrived((current) => {
                          const next = new Set(current);
                          next.delete(artifact.id);
                          return next;
                        })
                      }
                    />
                  ))}
                </div>
              </section>
            ))
          )}
        </>
      )}

      {opened ? (
        <GalleryViewer
          ids={viewerIds}
          items={items}
          opened={opened}
          onOpen={setOpened}
          actions={actionsFor}
        />
      ) : null}

      {filing || filingMany ? (
        <FileDialog
          artifacts={filingMany ?? (filing ? [filing] : [])}
          library={library}
          onClose={() => {
            setFiling(undefined);
            setFilingMany(undefined);
          }}
          onFile={(target) => {
            mark(filingMany ?? (filing ? [filing] : []), { collectionId: target });
            setFiling(undefined);
            if (filingMany) {
              setFilingMany(undefined);
              endSelecting();
            }
          }}
          onCreate={async (name) => {
            const folder = await saveCollection(name);
            setLibrary((current) => ({
              ...current,
              collections: [...current.collections, folder],
            }));
            mark(filingMany ?? (filing ? [filing] : []), { collectionId: folder.id });
            setFiling(undefined);
            if (filingMany) {
              setFilingMany(undefined);
              endSelecting();
            }
          }}
        />
      ) : null}

      {naming ? (
        <NameDialog
          title={naming.collection ? t("Rename collection") : t("New collection")}
          initial={naming.collection?.name ?? ""}
          onClose={() => setNaming(null)}
          onSave={async (name) => {
            const folder = await saveCollection(name, naming.collection?.id);
            setLibrary((current) => ({
              ...current,
              collections: naming.collection
                ? current.collections.map((entry) => (entry.id === folder.id ? folder : entry))
                : [...current.collections, folder],
            }));
            setNaming(null);
          }}
        />
      ) : null}

      <ConfirmDialog
        open={Boolean(removing)}
        onClose={() => setRemoving(undefined)}
        title={t("Delete this item?")}
        description={t("It is deleted from this device and from your other synced devices.")}
        confirmLabel={t("Delete")}
        destructive
        onConfirm={async () => {
          if (!removing) return;
          try {
            await remove(removing);
          } catch (cause) {
            setError(messageFromError(cause));
          }
          setRemoving(undefined);
        }}
      />
      <ConfirmDialog
        open={Boolean(removingMany)}
        onClose={() => setRemovingMany(undefined)}
        title={
          removingMany?.length === 1
            ? t("Delete this item?")
            : t("Delete these {count} items?", { count: removingMany?.length ?? 0 })
        }
        description={t("They are deleted from this device and from your other synced devices.")}
        confirmLabel={t("Delete")}
        destructive
        onConfirm={async () => {
          if (!removingMany) return;
          for (const artifact of removingMany) {
            try {
              await deleteArtifact(artifact);
            } catch (cause) {
              setError(messageFromError(cause));
            }
          }
          setRemovingMany(undefined);
          endSelecting();
          await reload().catch(() => undefined);
        }}
      />
      <ConfirmDialog
        open={Boolean(deletingFolder)}
        onClose={() => setDeletingFolder(undefined)}
        title={t("Delete the collection")}
        description={t("Its items stay in the gallery.")}
        confirmLabel={t("Delete")}
        destructive
        onConfirm={async () => {
          if (!deletingFolder) return;
          try {
            await deleteCollection(deletingFolder.id);
            setCollectionId(null);
            setLibrary(await loadLibrary());
          } catch (cause) {
            setError(messageFromError(cause));
          }
          setDeletingFolder(undefined);
        }}
      />
    </section>
  );
}

function GalleryViewer({
  ids,
  items,
  opened,
  onOpen,
  actions,
}: {
  ids: string[];
  items: StudioArtifact[];
  opened: string;
  onOpen: (id: string | undefined) => void;
  actions: (artifact: StudioArtifact) => ReactNode;
}) {
  // Deleted files leave; everything else the viewer opened with stays.
  const byId = new Map(items.map((item) => [item.id, item]));
  const list = ids.flatMap((id) => byId.get(id) ?? []);
  const index = list.findIndex((artifact) => artifact.id === opened);
  if (index < 0) return null;
  return (
    <MediaViewer
      items={list.map((artifact) => ({
        artifact,
        title: artifact.title || artifact.prompt?.trim() || undefined,
      }))}
      index={index}
      onIndex={(next) => onOpen(list[next]?.id)}
      onClose={() => onOpen(undefined)}
      actions={actions}
    />
  );
}

function GalleryCard({
  artifact,
  favorite,
  markable,
  onOpen,
  onFavorite,
  onFile,
  onExport,
  onDelete,
  onAdd,
  arrived,
  onArrived,
  selected,
}: {
  artifact: StudioArtifact;
  favorite: boolean;
  markable: boolean;
  /** In select mode, whether it is picked; `undefined` outside it. */
  selected?: boolean;
  onOpen: () => void;
  onFavorite: () => void;
  onFile: () => void;
  onExport: () => void;
  onDelete: () => void;
  /** Beside a timeline: the card can be dragged onto a track, or added. */
  onAdd?: () => void;
  /** A render that just landed: it fades in, once. */
  arrived?: boolean;
  onArrived?: () => void;
}) {
  const label = artifact.title || artifact.prompt?.trim() || artifact.fileName;
  const dragsToTimeline = Boolean(onAdd) && selected === undefined;
  return (
    <figure
      className="studio-gallery-card"
      data-kind={artifact.kind}
      data-selected={selected ? "true" : undefined}
      data-arrived={arrived ? "true" : undefined}
      onAnimationEnd={
        arrived
          ? (event) => {
              if (event.target === event.currentTarget) onArrived?.();
            }
          : undefined
      }
      draggable={dragsToTimeline || undefined}
      onDragStart={
        dragsToTimeline
          ? (event) => {
              event.dataTransfer.setData(MONTAGE_ARTIFACT_MIME, artifact.id);
              event.dataTransfer.setData("text/plain", label);
              event.dataTransfer.effectAllowed = "copy";
            }
          : undefined
      }
    >
      <button
        type="button"
        className="studio-gallery-open"
        aria-label={
          selected === undefined
            ? t("Open {name}", { name: label })
            : t("Select {name}", { name: label })
        }
        aria-pressed={selected}
        onClick={onOpen}
      >
        <CardVisual artifact={artifact} />
        {favorite ? (
          <span className="studio-gallery-favorite" aria-hidden>
            <IconHeartFilled size={13} />
          </span>
        ) : null}
      </button>
      <figcaption className="studio-card-meta">
        <span className="studio-card-prompt" title={artifact.prompt}>
          {label}
        </span>
        <span className="studio-card-actions">
          {onAdd ? (
            <button
              type="button"
              className="studio-icon-button"
              aria-label={t("Add {name} to the timeline", { name: label })}
              title={t("Add to the timeline")}
              onClick={onAdd}
            >
              <IconPlusMedium size={14} />
            </button>
          ) : null}
          {/* Beside a timeline the column is narrow: a card offers the one
           * thing done there, and everything else stays in the viewer. */}
          {markable && !onAdd ? (
            <button
              type="button"
              className="studio-icon-button"
              aria-pressed={favorite}
              aria-label={favorite ? t("Remove from favorites") : t("Add to favorites")}
              title={favorite ? t("Remove from favorites") : t("Add to favorites")}
              onClick={onFavorite}
            >
              {favorite ? <IconHeartFilled size={14} /> : <IconHeart size={14} />}
            </button>
          ) : null}
          {markable && !onAdd ? (
            <button
              type="button"
              className="studio-icon-button"
              aria-label={t("Add to a collection")}
              title={t("Add to a collection")}
              onClick={onFile}
            >
              <IconFolderAddRight size={14} />
            </button>
          ) : null}
          {onAdd ? null : (
            <>
              <button
                type="button"
                className="studio-icon-button"
                aria-label={t("Save a copy")}
                title={t("Save a copy")}
                onClick={onExport}
              >
                <IconArrowDownCircle size={14} />
              </button>
              <button
                type="button"
                className="studio-icon-button"
                aria-label={t("Delete")}
                title={t("Delete")}
                onClick={onDelete}
              >
                <IconTrashCanSimple size={14} />
              </button>
            </>
          )}
        </span>
      </figcaption>
    </figure>
  );
}

/** Images stream from disk on the desktop; a clip shows its poster, decoded
 * once and cached; a sound shows what it is. */
function CardVisual({ artifact }: { artifact: StudioArtifact }) {
  const audio = AUDIO_KINDS.includes(artifact.kind);
  const thumbnail = useArtifactThumbnail(artifact.kind === "video" ? artifact : null);
  if (artifact.kind === "image") {
    return <img src={artifactSrc(artifact)} alt="" loading="lazy" decoding="async" />;
  }
  if (audio) {
    return (
      <span className="studio-gallery-sound" aria-hidden>
        <IconAudio size={24} />
      </span>
    );
  }
  return (
    <>
      {thumbnail?.kind === "still" ? (
        <img src={thumbnail.src} alt="" loading="lazy" decoding="async" />
      ) : (
        <span className="studio-gallery-sound" aria-hidden />
      )}
      <span className="studio-gallery-play" aria-hidden>
        <IconPlay size={12} />
      </span>
    </>
  );
}

function FolderCard({
  folder,
  items,
  onOpen,
}: {
  folder: StudioCollection;
  items: StudioArtifact[];
  onOpen: () => void;
}) {
  const cover = items.find((item) => item.kind === "image" || item.kind === "video");
  return (
    <button type="button" className="studio-gallery-folder" onClick={onOpen}>
      <span className="studio-gallery-folder-cover">
        {cover ? <CardVisual artifact={cover} /> : <IconFolder1 size={22} aria-hidden />}
      </span>
      <span className="studio-gallery-folder-name">{folder.name}</span>
      <span className="studio-gallery-folder-count">
        {items.length === 1 ? t("1 item") : t("{count} items", { count: items.length })}
      </span>
    </button>
  );
}

function FileDialog({
  artifacts,
  library,
  onClose,
  onFile,
  onCreate,
}: {
  artifacts: StudioArtifact[];
  library: StudioLibrary;
  onClose: () => void;
  onFile: (collectionId: string | null) => void;
  onCreate: (name: string) => Promise<void>;
}) {
  // The collection they all share, if they share one.
  const homes = new Set(
    artifacts.map((artifact) => markOf(library, artifact)?.collectionId ?? null),
  );
  const current = homes.size === 1 ? [...homes][0] : null;
  const [name, setName] = useState("");
  const [failure, setFailure] = useState("");
  return (
    <Dialog open onClose={onClose} title={t("Add to a collection")}>
      <div className="dialog-body studio-gallery-file">
        {library.collections.map((folder) => (
          <button
            key={folder.id}
            type="button"
            className="studio-gallery-file-option"
            aria-pressed={folder.id === current}
            onClick={() => onFile(folder.id)}
          >
            <IconFolder1 size={14} aria-hidden />
            {folder.name}
          </button>
        ))}
        {current ? (
          <button type="button" className="studio-gallery-file-option" onClick={() => onFile(null)}>
            {t("Take out of its collection")}
          </button>
        ) : null}
        <form
          className="studio-gallery-file-new"
          onSubmit={(event) => {
            event.preventDefault();
            const trimmed = name.trim();
            if (!trimmed) return;
            void onCreate(trimmed).catch((cause) => setFailure(messageFromError(cause)));
          }}
        >
          <input
            className="studio-input"
            value={name}
            placeholder={t("Collection name")}
            aria-label={t("Collection name")}
            onChange={(event) => setName(event.currentTarget.value)}
          />
          <button type="submit" className="btn btn-secondary" disabled={!name.trim()}>
            {t("New collection")}
          </button>
        </form>
        {failure ? <p role="alert">{failure}</p> : null}
      </div>
    </Dialog>
  );
}

function NameDialog({
  title,
  initial,
  onClose,
  onSave,
}: {
  title: string;
  initial: string;
  onClose: () => void;
  onSave: (name: string) => Promise<void>;
}) {
  const [name, setName] = useState(initial);
  const [failure, setFailure] = useState("");
  const submit = () => {
    const trimmed = name.trim();
    if (!trimmed) return;
    void onSave(trimmed).catch((cause) => setFailure(messageFromError(cause)));
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title={title}
      footer={
        <>
          <button type="button" className="btn btn-secondary" onClick={onClose}>
            {t("Cancel")}
          </button>
          <button
            type="button"
            className="studio-primary-button"
            disabled={!name.trim()}
            onClick={submit}
          >
            {initial ? t("Rename") : t("Create")}
          </button>
        </>
      }
    >
      <form
        className="dialog-body"
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        <input
          className="studio-input"
          value={name}
          aria-label={t("Collection name")}
          placeholder={t("Collection name")}
          onChange={(event) => setName(event.currentTarget.value)}
        />
        {failure ? <p role="alert">{failure}</p> : null}
      </form>
    </Dialog>
  );
}
