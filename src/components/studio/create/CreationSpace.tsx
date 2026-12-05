// A project's creation space (ADR-0170): the creation panel on the left,
// Image, Video or Audio, and the project's media in the middle, where every
// render made here lands and opens in the black viewer. The panel is the
// desks' own screens, drawn as a panel by the creation context; the media is
// the gallery, scoped to the project.
//
// "Untitled project" is made by the first render that needs it (a render
// handed to the queue, a file saved, a file brought in), never by opening
// the space: leaving an empty space leaves nothing behind.

import { IconChevronDownSmall } from "central-icons/IconChevronDownSmall";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { supportsBackgroundRemoval } from "../../../lib/studio/catalog";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import {
  CreationContext,
  type CreationPlace,
  STUDIO_MEDIA_CHANGED_EVENT,
} from "../../../lib/studio/creation-place";
import {
  useCreationRendersInFlight,
  useRunningMediaJobs,
} from "../../../lib/studio/media-jobs-live";
import {
  getProject,
  LAST_PROJECT_KEY,
  newProject,
  type ProjectDocument,
  saveProject,
} from "../../../lib/studio/projects";
import type { MediaCatalog } from "../../../lib/studio/types";
import { Popover } from "../../ui/Popover";
import { SegmentedControl } from "../../ui/SegmentedControl";
import { AudioStudio } from "../AudioStudio";
import { DeskTools } from "../desk/StudioDesk";
import { fileIntoProject } from "../home/home-request";
import { ImageStudio } from "../ImageStudio";
import { StudioGalleryDesktop } from "../StudioGalleryDesktop";
import type { CreateMode, FilmSection, StudioPlace } from "../studio-place";
import { VideoStudio } from "../VideoStudio";
import "./create.css";

type ImageCreateTool = "create" | "upscale" | "cutout";

/** The film sections a project can open on, and whether it has them yet. */
function filmSections(document: ProjectDocument | undefined): {
  section: FilmSection;
  label: string;
  filled: boolean;
}[] {
  return [
    { section: "script", label: t("Script"), filled: Boolean(document?.script?.trim()) },
    { section: "shots", label: t("Shots"), filled: Boolean(document?.shots.length) },
    { section: "bible", label: t("Bible"), filled: Boolean(document?.bible?.length) },
    { section: "music", label: t("Music"), filled: Boolean(document?.score) },
  ];
}

export function CreationSpace({
  projectId,
  mode,
  catalog,
  onPlace,
}: {
  projectId?: string;
  mode: CreateMode;
  catalog: MediaCatalog;
  /** Goes elsewhere, or names this space's project once it is made. */
  onPlace: (place: StudioPlace) => void;
}) {
  const [project, setProject] = useState<{
    id: string;
    name: string;
    document?: ProjectDocument;
  }>();
  const [notice, setNotice] = useState("");
  const cutoutAvailable = supportsBackgroundRemoval(catalog);
  const [chosenTool, setImageTool] = useState<ImageCreateTool>("create");
  const imageTool = chosenTool === "cutout" && !cutoutAvailable ? "create" : chosenTool;

  // A render that finishes after the space was left still files into its
  // project, but does not pull the person back to it.
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const go = useCallback(
    (next: StudioPlace) => {
      if (mounted.current) onPlace(next);
    },
    [onPlace],
  );

  // The project named by the place, while it exists and is not archived;
  // otherwise the space is an untitled one, and says so in its place. A
  // render waits for this reading: it never files into a new project while
  // the place names one.
  const loading = useRef<Promise<"found" | "gone" | "failed"> | undefined>(undefined);
  useEffect(() => {
    if (!projectId) {
      loading.current = undefined;
      setProject(undefined);
      return;
    }
    if (project?.id === projectId) return;
    let cancelled = false;
    const reading = getProject(projectId);
    loading.current = reading.then(
      (found) => (found && !found.archived ? "found" : "gone"),
      () => "failed" as const,
    );
    reading
      .then((found) => {
        if (cancelled) return;
        if (!found || found.archived) {
          setProject(undefined);
          go({ place: "project", mode });
          return;
        }
        setProject({ id: found.id, name: found.name, document: found.document });
        try {
          window.localStorage.setItem(LAST_PROJECT_KEY, found.id);
        } catch {
          // Remembering the project is a nicety.
        }
      })
      .catch((cause) => {
        if (!cancelled) setNotice(messageFromError(cause));
      });
    return () => {
      cancelled = true;
    };
  }, [projectId, project?.id, mode, go]);

  // The project, made on demand and once: concurrent renders share the one
  // promise, and a failure is forgotten so the next render tries again.
  const current = useRef<{ id: string; name: string } | undefined>(undefined);
  current.current = project && project.id === projectId ? project : undefined;
  const named = useRef(projectId);
  named.current = projectId;
  const making = useRef<Promise<{ id: string; name: string }> | undefined>(undefined);
  const modeRef = useRef(mode);
  modeRef.current = mode;
  const resolve = useCallback(async () => {
    if (current.current) return current.current;
    if (named.current) {
      // The place names a project still being read: wait for it, and never
      // replace it with a new one because it was slow or could not be read.
      const id = named.current;
      const outcome = await loading.current;
      // Read again: the reading may have set it while this waited.
      const loaded = (): { id: string; name: string } | undefined => current.current;
      if (outcome === "found") return { id, name: loaded()?.name ?? "" };
      if (outcome !== "gone") throw new Error(t("The project could not be opened."));
    }
    making.current ??= (async () => {
      const saved = await saveProject(newProject(t("Untitled project")), null);
      const made = { id: saved.id, name: saved.name };
      current.current = made;
      setProject({ ...made, document: saved.document });
      go({ place: "project", projectId: saved.id, mode: modeRef.current });
      return made;
    })();
    try {
      return await making.current;
    } catch (cause) {
      making.current = undefined;
      throw cause;
    }
  }, [go]);

  const [key] = useState(() => crypto.randomUUID());
  const place = useMemo<CreationPlace>(
    () => ({
      key,
      project: async () => {
        try {
          return (await resolve()).id;
        } catch (cause) {
          setNotice(
            t("The project could not be made: {reason}", { reason: messageFromError(cause) }),
          );
          return undefined;
        }
      },
      file: async (artifactId) => {
        try {
          await fileIntoProject(artifactId, await resolve());
          setNotice("");
        } catch {
          setNotice(t("Saved in the gallery. It could not be added to the project."));
        }
        window.dispatchEvent(new Event(STUDIO_MEDIA_CHANGED_EVENT));
      },
    }),
    [key, resolve],
  );

  // What is still rendering for this project: queued renders by their row,
  // synchronous ones by the space that asked.
  const rows = useRunningMediaJobs();
  const queued = rows.filter((row) => row.projectId && row.projectId === project?.id);
  const synchronous = useCreationRendersInFlight(key);
  // A queued render that lands leaves the list: the media reloads to show it.
  const queuedIds = queued.map((row) => row.id).join(",");
  const previous = useRef(queuedIds);
  useEffect(() => {
    if (previous.current !== queuedIds) {
      previous.current = queuedIds;
      window.dispatchEvent(new Event(STUDIO_MEDIA_CHANGED_EVENT));
    }
  }, [queuedIds]);
  const live =
    queued.length + synchronous > 0 ? (
      <>
        {queued.map((row) => (
          <LiveTile key={row.id} label={row.prompt} kind={row.kind} />
        ))}
        {Array.from({ length: synchronous }, (_, index) => (
          // A synchronous render has no row and so no name of its own.
          // biome-ignore lint/suspicious/noArrayIndexKey: interchangeable placeholders
          <LiveTile key={`now-${index}`} kind={mode === "audio" ? "music" : mode} />
        ))}
      </>
    ) : undefined;

  const name = project?.name ?? t("Untitled project");
  const sections = filmSections(project?.document);
  const sectionsButton = useRef<HTMLButtonElement>(null);
  const [sectionsOpen, setSectionsOpen] = useState(false);
  const unmade = !project;

  const imageTools = (
    <DeskTools
      value={imageTool}
      onChange={setImageTool}
      label={t("Image tool")}
      options={[
        { value: "create", label: t("Create") },
        { value: "upscale", label: t("Upscale") },
        // Offered where the backend can do it, as on the desk.
        ...(cutoutAvailable ? [{ value: "cutout" as const, label: t("Cutout") }] : []),
      ]}
    />
  );

  return (
    <CreationContext.Provider value={place}>
      <div className="studio-create">
        <header className="studio-create-head">
          <h2 className="studio-create-name">{name}</h2>
          <SegmentedControl
            value="create"
            onValueChange={(next) => {
              if (next !== "timeline") return;
              if (!project) {
                setNotice(t("The project is made by its first render."));
                return;
              }
              onPlace({
                place: "projects",
                section: "films",
                open: { projectId: project.id, section: "montage" },
              });
            }}
            aria-label={t("Project space")}
            options={[
              { value: "create", label: t("Create") },
              { value: "timeline", label: t("Timeline") },
            ]}
          />
          <button
            ref={sectionsButton}
            type="button"
            className="btn btn-ghost studio-create-sections"
            aria-haspopup="menu"
            aria-expanded={sectionsOpen}
            disabled={unmade}
            title={unmade ? t("The project is made by its first render.") : undefined}
            onClick={() => setSectionsOpen((open) => !open)}
          >
            {t("Film sections")}
            <IconChevronDownSmall size={14} aria-hidden />
          </button>
          <Popover
            anchorRef={sectionsButton}
            open={sectionsOpen}
            onClose={() => setSectionsOpen(false)}
            label={t("Film sections")}
            className="studio-create-workflow-menu"
            role="menu"
            tone="stage"
            width={240}
          >
            {sections.map((entry) => (
              <button
                key={entry.section}
                type="button"
                role="menuitem"
                className="studio-create-workflow-item"
                onClick={() => {
                  setSectionsOpen(false);
                  if (!project) return;
                  onPlace({
                    place: "projects",
                    section: "films",
                    open: { projectId: project.id, section: entry.section },
                  });
                }}
              >
                <span className="studio-create-workflow-label">{entry.label}</span>
                <span className="studio-create-workflow-hint">
                  {entry.filled ? t("In this project") : t("Empty for now")}
                </span>
              </button>
            ))}
          </Popover>
        </header>
        {notice ? (
          <p className="studio-create-notice-line" role="status">
            {notice}
          </p>
        ) : null}
        <div className="studio-create-body">
          <aside className="studio-create-panel studio-inspector" aria-label={t("Create")}>
            <SegmentedControl
              value={mode}
              onValueChange={(next) =>
                onPlace({ place: "project", projectId: project?.id ?? projectId, mode: next })
              }
              aria-label={t("Kind of media")}
              options={[
                { value: "image", label: t("Image") },
                { value: "video", label: t("Video") },
                { value: "audio", label: t("Audio") },
              ]}
            />
            {mode === "image" ? (
              <ImageStudio catalog={catalog} tool={imageTool} tools={imageTools} />
            ) : mode === "video" ? (
              <VideoStudio catalog={catalog} />
            ) : (
              <AudioStudio catalog={catalog} />
            )}
          </aside>
          <section className="studio-create-media" aria-label={t("Media")}>
            <StudioGalleryDesktop
              projectId={project?.id ?? null}
              live={live}
              onImported={(artifact) => place.file(artifact.id)}
            />
          </section>
        </div>
      </div>
    </CreationContext.Provider>
  );
}

/** A render on its way, in the media's grid until its file lands. */
function LiveTile({ label, kind }: { label?: string; kind: string }) {
  return (
    <figure className="studio-gallery-card studio-create-live" data-kind={kind}>
      <div className="studio-gallery-open studio-create-live-surface" aria-hidden />
      <figcaption className="studio-card-meta">
        <span className="studio-card-prompt">{label?.trim() || t("Rendering")}</span>
      </figcaption>
    </figure>
  );
}
