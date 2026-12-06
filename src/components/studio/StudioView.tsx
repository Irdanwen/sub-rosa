// Studio: the creative workspace (image, video, audio, projects) on top of
// the Carpe Diem media surface. Model availability, generation constraints,
// and prices all come from the merged catalog — nothing here hardcodes what
// a backend can do today.
//
// A dark room in either theme, in four places (ADR-0170): Home, Projects,
// Apps and Gallery, under a thin bar with the breadcrumb and the balance. The
// Image, Video and Audio desks (ADR-0111) are reached from the home until the
// project's creation panel takes them over; Retouch, Compose, Upscale and
// Cutout are tools of Image; the films and the Bible are Projects, and a
// project's montage is its timeline. "Projects" shows only under the Studio's own breadcrumb, because
// the sidebar's projects are the chat's (ADR-0085).

import { t } from "../../lib/i18n";
import { OPEN_STUDIO_TAB_EVENT, STUDIO_TAB_STORAGE_KEY } from "./studio-keys";
import {
  type CreateMode,
  type FilmSection,
  locationOf,
  type ProjectSection,
  STUDIO_HOME,
  type StudioDesk,
  type StudioLocation,
  type StudioPlace,
  savedNameOf,
  studioPlaceFor,
} from "./studio-place";
import { StudioHome } from "./home/StudioHome";
import { readLastProject } from "./home/home-request";
import { CreationSpace } from "./create/CreationSpace";
import { TimelineSpace } from "./timeline/TimelineSpace";
import { PortalHost } from "../ui/PortalHost";
import { useCallback, useEffect, useRef, useState } from "react";
import { useRendersInFlight } from "../../lib/studio/media-jobs-live";
import { recoverableView } from "../../app/recoverable-view";
import type { ChainShot } from "../../lib/studio/chain";
import { supportsBackgroundRemoval } from "../../lib/studio/catalog";
import { EmptyState } from "../ui/EmptyState";
import { SegmentedControl } from "../ui/SegmentedControl";
import { Spinner } from "../ui/Spinner";
import { BibleStudio } from "./BibleStudio";
import { ProjectStudio } from "./ProjectStudio";
import { AudioStudio } from "./AudioStudio";
import { ImageStudio, type ImageTool } from "./ImageStudio";
import { StudioGalleryDesktop } from "./StudioGalleryDesktop";
import { VideoStudio } from "./VideoStudio";
import { useMediaCatalog } from "./useMediaCatalog";
import { DeskTools } from "./desk/StudioDesk";
import { StudioStatus, useStudioRunningCount } from "./desk/StudioStatus";
import {
  dismissStandaloneImageFailure,
  observeStandaloneImageJobs,
  readStandaloneImageFailures,
  STUDIO_IMAGE_FAILED_EVENT,
} from "../../lib/studio/image-job-recovery";
import { OPEN_COMPOSE_EVENT, OPEN_COMPOSE_RECIPE_EVENT } from "../../lib/studio/compose/jobs";
import { OPEN_RETOUCH_EVENT } from "../../lib/studio/retouch/jobs";
import { OPEN_TEMPLATE_EVENT, OPEN_WORKFLOW_EVENT } from "../../lib/studio/workflow/open";
import "./stage/stage.css";
import "./desk/desk.css";

// The workflow canvas pulls in @xyflow/react; only the Apps tab pays for it.
const WorkflowStudio = recoverableView(async () => {
  const module = await import("./WorkflowStudio");
  return { default: module.WorkflowStudio };
});

// The composer loads with its tool.
const ComposeStudio = recoverableView(async () => {
  const module = await import("./compose/ComposeStudio");
  return { default: module.ComposeStudio };
});

// The retouch canvas and its tools load with the tool.
const RetouchStudio = recoverableView(async () => {
  const module = await import("./retouch/RetouchStudio");
  return { default: module.RetouchStudio };
});

const TAB_STORAGE_KEY = STUDIO_TAB_STORAGE_KEY;

function initialPlace(): StudioPlace {
  try {
    return studioPlaceFor(window.localStorage.getItem(TAB_STORAGE_KEY), readLastProject());
  } catch {
    return STUDIO_HOME;
  }
}

/** Studio places in the bar, in order. */
const LOCATIONS: StudioLocation[] = ["home", "projects", "apps", "gallery"];

export function StudioView() {
  useEffect(() => observeStandaloneImageJobs(), []);
  const [imageFailures, setImageFailures] = useState(readStandaloneImageFailures);
  useEffect(() => {
    const refresh = () => setImageFailures(readStandaloneImageFailures());
    window.addEventListener(STUDIO_IMAGE_FAILED_EVENT, refresh);
    return () => window.removeEventListener(STUDIO_IMAGE_FAILED_EVENT, refresh);
  }, []);
  const [initial] = useState(initialPlace);
  // The place, kept as its parts so the projects keep their section while
  // the person is elsewhere. Going home leaves the desk: the home is the way
  // to every desk, and the bar's Home has to lead there from one.
  const [location, setLocation] = useState<StudioLocation>(locationOf(initial));
  const [desk, setDesk] = useState<StudioDesk | undefined>(
    initial.place === "desk" ? initial.desk : undefined,
  );
  const [imageTool, setImageTool] = useState<ImageTool>(
    initial.place === "desk" ? (initial.tool ?? "create") : "create",
  );
  const [section, setSection] = useState<ProjectSection>(
    initial.place === "projects" ? initial.section : "films",
  );
  /** A project's creation space or timeline, when Projects shows one rather
   * than the list (ADR-0170). */
  const [space, setSpace] = useState<
    { projectId?: string; mode: CreateMode; timeline?: boolean } | undefined
  >(
    initial.place === "project"
      ? {
          projectId: initial.projectId,
          mode: initial.mode,
          timeline: initial.space === "timeline",
        }
      : undefined,
  );
  /** A project the film sections open by id, consumed once. */
  const [filmRequest, setFilmRequest] = useState<
    { projectId: string; section: FilmSection } | undefined
  >(undefined);
  const clearFilmRequest = useCallback(() => setFilmRequest(undefined), []);
  /** Go somewhere. A desk is under the home; the home itself leaves the desk. */
  const go = useCallback((place: StudioPlace) => {
    setLocation(locationOf(place));
    if (place.place === "desk") {
      setDesk(place.desk);
      // A tool named is a tool opened; a desk named alone keeps the one in use.
      if (place.desk === "image" && place.tool) setImageTool(place.tool);
    } else if (place.place === "home") {
      setDesk(undefined);
    } else if (place.place === "projects") {
      setSection(place.section);
      setSpace(undefined);
      if (place.open) setFilmRequest(place.open);
    } else if (place.place === "project") {
      setSpace({
        projectId: place.projectId,
        mode: place.mode,
        timeline: place.space === "timeline",
      });
    }
  }, []);
  const place: StudioPlace =
    location === "home"
      ? desk
        ? { place: "desk", desk, tool: desk === "image" ? imageTool : undefined }
        : STUDIO_HOME
      : location === "projects"
        ? space
          ? {
              place: "project",
              projectId: space.projectId,
              mode: space.mode,
              ...(space.timeline ? { space: "timeline" as const } : {}),
            }
          : { place: "projects", section }
        : { place: location };
  const { catalog, error, loading, retry } = useMediaCatalog();
  // Synchronous renders write no job row; the desk that runs one says so.
  const running = useStudioRunningCount(useRendersInFlight());
  const openGallery = useCallback(() => go({ place: "gallery" }), [go]);

  // A shot chain on its way to the montage: the video hands over the cut
  // list and the timeline appends it once, in the project it was made in.
  // From a desk, outside any project, it is a film of its own: an untitled
  // project its arrival makes, never the last project opened.
  const [pendingCuts, setPendingCuts] = useState<ChainShot[] | undefined>(undefined);
  const assembleChain = useCallback(
    (cuts: ChainShot[], projectId?: string) => {
      setPendingCuts(cuts);
      go({
        place: "project",
        projectId,
        mode: "video",
        space: "timeline",
      });
    },
    [go],
  );
  const clearPendingCuts = useCallback(() => setPendingCuts(undefined), []);

  // The shell's "New image", "New video" and "New app" open the matching tab.
  useEffect(() => {
    const onOpen = (event: Event) =>
      go(studioPlaceFor((event as CustomEvent<string>).detail, readLastProject()));
    window.addEventListener(OPEN_STUDIO_TAB_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_STUDIO_TAB_EVENT, onOpen);
  }, [go]);

  // Any surface showing an image can hand it to the Retouch tool.
  const [pendingRetouch, setPendingRetouch] = useState<string | undefined>(undefined);
  const clearPendingRetouch = useCallback(() => setPendingRetouch(undefined), []);
  useEffect(() => {
    const onOpen = (event: Event) => {
      const artifactId = (event as CustomEvent<string>).detail;
      if (typeof artifactId !== "string" || !artifactId) return;
      setPendingRetouch(artifactId);
      go({ place: "desk", desk: "image", tool: "retouch" });
    };
    window.addEventListener(OPEN_RETOUCH_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_RETOUCH_EVENT, onOpen);
  }, [go]);

  // The gallery leads back to the workflow that made a file.
  const [pendingWorkflow, setPendingWorkflow] = useState<string | undefined>(undefined);
  const clearPendingWorkflow = useCallback(() => setPendingWorkflow(undefined), []);
  useEffect(() => {
    const onOpen = (event: Event) => {
      const workflowId = (event as CustomEvent<string>).detail;
      if (typeof workflowId !== "string" || !workflowId) return;
      setPendingWorkflow(workflowId);
      go({ place: "apps" });
    };
    window.addEventListener(OPEN_WORKFLOW_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_WORKFLOW_EVENT, onOpen);
  }, [go]);

  // And to the Compose tool.
  const [pendingCompose, setPendingCompose] = useState<string | undefined>(undefined);
  const clearPendingCompose = useCallback(() => setPendingCompose(undefined), []);
  useEffect(() => {
    const onOpen = (event: Event) => {
      const artifactId = (event as CustomEvent<string>).detail;
      if (typeof artifactId !== "string" || !artifactId) return;
      setPendingCompose(artifactId);
      go({ place: "desk", desk: "image", tool: "compose" });
    };
    window.addEventListener(OPEN_COMPOSE_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_COMPOSE_EVENT, onOpen);
  }, [go]);

  // The home's mosaic starts a workflow from a template, in Apps.
  const [pendingTemplate, setPendingTemplate] = useState<string | undefined>(undefined);
  const clearPendingTemplate = useCallback(() => setPendingTemplate(undefined), []);
  useEffect(() => {
    const onOpen = (event: Event) => {
      const templateId = (event as CustomEvent<string>).detail;
      if (typeof templateId !== "string" || !templateId) return;
      setPendingTemplate(templateId);
      go({ place: "apps" });
    };
    window.addEventListener(OPEN_TEMPLATE_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_TEMPLATE_EVENT, onOpen);
  }, [go]);

  // And opens Compose on a recipe, before any image is chosen.
  const [pendingRecipe, setPendingRecipe] = useState<string | undefined>(undefined);
  const clearPendingRecipe = useCallback(() => setPendingRecipe(undefined), []);
  useEffect(() => {
    const onOpen = (event: Event) => {
      const packId = (event as CustomEvent<string>).detail;
      if (typeof packId !== "string" || !packId) return;
      setPendingRecipe(packId);
      go({ place: "desk", desk: "image", tool: "compose" });
    };
    window.addEventListener(OPEN_COMPOSE_RECIPE_EVENT, onOpen);
    return () => window.removeEventListener(OPEN_COMPOSE_RECIPE_EVENT, onOpen);
  }, [go]);

  // What is remembered is the most specific place, so a reopened Studio comes
  // back to the tool or section, not only the place.
  const savedName = savedNameOf(place);
  useEffect(() => {
    try {
      window.localStorage.setItem(TAB_STORAGE_KEY, savedName);
    } catch {
      // Place memory is a nicety, not state.
    }
  }, [savedName]);

  // A tile, a shortcut or a crumb goes with the place it left, and the focus
  // with it, back to the top of the document. Where it was lost, it lands on
  // the bar's mark of where the person now is: the desk on a desk, the place
  // elsewhere. Focus the person put somewhere still standing is left alone.
  const bar = useRef<HTMLElement>(null);
  const placeKey =
    location === "home" && desk
      ? `desk:${desk}`
      : location === "projects" && space
        ? "space"
        : location;
  const firstPlace = useRef(true);
  useEffect(() => {
    if (firstPlace.current) {
      firstPlace.current = false;
      return;
    }
    const active = document.activeElement;
    if (active && active !== document.body && active.isConnected) return;
    const mark = bar.current?.querySelector<HTMLElement>(
      placeKey.startsWith("desk:")
        ? '.studio-breadcrumb [aria-pressed="true"]'
        : '.studio-section-nav [aria-pressed="true"]',
    );
    mark?.focus();
  }, [placeKey]);

  const cutoutAvailable = catalog ? supportsBackgroundRemoval(catalog) : false;
  useEffect(() => {
    if (catalog && !cutoutAvailable && imageTool === "cutout") setImageTool("create");
  }, [catalog, cutoutAvailable, imageTool]);
  const imageTools = (
    <DeskTools
      value={imageTool}
      onChange={setImageTool}
      label={t("Image tool")}
      options={[
        { value: "create", label: t("Create") },
        { value: "retouch", label: t("Retouch") },
        { value: "compose", label: t("Compose") },
        { value: "upscale", label: t("Upscale") },
        ...(cutoutAvailable ? [{ value: "cutout" as const, label: t("Cutout") }] : []),
      ]}
    />
  );

  const tab =
    place.place === "desk" ? place.desk : place.place === "project" ? "space" : place.place;
  // A request from the mosaic is for the place it opened; left before it was
  // taken up (the catalog still loading), it is dropped, not kept for later.
  const onCompose = tab === "image" && imageTool === "compose";
  useEffect(() => {
    if (tab !== "apps") setPendingTemplate(undefined);
  }, [tab]);
  useEffect(() => {
    if (!onCompose) setPendingRecipe(undefined);
  }, [onCompose]);
  const onDesk =
    tab === "image" || tab === "video" || tab === "audio" || tab === "gallery" || tab === "space";

  const body =
    tab === "home" ? (
      <StudioHome
        onOpen={go}
        catalog={catalog}
        catalogLoading={loading}
        catalogError={error}
        onRetryCatalog={retry}
      />
    ) : tab === "gallery" ? (
      // The gallery reads files on this device and needs no model catalog:
      // it stays open offline and when the catalog fails.
      <StudioGalleryDesktop />
    ) : loading ? (
      <div className="studio-loading">
        <Spinner aria-label={t("Loading models")} />
      </div>
    ) : error || !catalog ? (
      <EmptyState
        title={t("Couldn't load the model catalog")}
        description={error ?? t("The model catalog did not respond. Try again in a moment.")}
        action={
          <button type="button" className="btn btn-secondary" onClick={retry}>
            {t("Try again")}
          </button>
        }
      />
    ) : tab === "image" ? (
      imageTool === "retouch" || imageTool === "compose" ? (
        <div className="studio-tool-room">
          <div className="studio-desk-toolbar">{imageTools}</div>
          {imageTool === "retouch" ? (
            <RetouchStudio
              catalog={catalog}
              pendingArtifactId={pendingRetouch}
              onPendingApplied={clearPendingRetouch}
            />
          ) : (
            <ComposeStudio
              catalog={catalog}
              pendingArtifactId={pendingCompose}
              onPendingApplied={clearPendingCompose}
              pendingRecipeId={pendingRecipe}
              onPendingRecipeApplied={clearPendingRecipe}
            />
          )}
        </div>
      ) : (
        <ImageStudio
          catalog={catalog}
          tool={imageTool}
          tools={imageTools}
          onOpenGallery={openGallery}
        />
      )
    ) : tab === "video" ? (
      <VideoStudio catalog={catalog} onAssembleChain={assembleChain} onOpenGallery={openGallery} />
    ) : tab === "audio" ? (
      <AudioStudio catalog={catalog} onOpenGallery={openGallery} />
    ) : tab === "space" && space?.timeline ? (
      <TimelineSpace
        projectId={space.projectId}
        mode={space.mode}
        catalog={catalog}
        onPlace={go}
        pendingCuts={pendingCuts}
        onPendingCutsApplied={clearPendingCuts}
      />
    ) : tab === "space" && space ? (
      <CreationSpace
        projectId={space.projectId}
        mode={space.mode}
        catalog={catalog}
        onPlace={go}
        onAssembleChain={assembleChain}
      />
    ) : tab === "apps" ? (
      // The apps take the whole room, like the Image tools: a library of
      // cards, then a canvas.
      <div className="studio-tool-room studio-apps-room">
        <WorkflowStudio
          catalog={catalog}
          pendingWorkflowId={pendingWorkflow}
          onPendingWorkflowOpened={clearPendingWorkflow}
          pendingTemplateId={pendingTemplate}
          onPendingTemplateApplied={clearPendingTemplate}
        />
      </div>
    ) : (
      <div className="studio-projects">
        <SegmentedControl
          value={section}
          onValueChange={(next) => go({ place: "projects", section: next })}
          aria-label={t("Projects section")}
          options={[
            { value: "films", label: t("Film projects") },
            { value: "bible", label: t("Bible") },
          ]}
        />
        {section === "films" ? (
          <ProjectStudio
            catalog={catalog}
            openRequest={filmRequest}
            onOpenRequestApplied={clearFilmRequest}
            onCreate={(projectId) => go({ place: "project", projectId, mode: "image" })}
            onOpenTimeline={(projectId) =>
              go({ place: "project", projectId, mode: "video", space: "timeline" })
            }
          />
        ) : (
          <BibleStudio
            catalog={catalog}
            onMakeAFilm={() => go({ place: "projects", section: "films" })}
          />
        )}
      </div>
    );

  const placeLabels: Record<StudioLocation, string> = {
    home: t("Home"),
    projects: t("Projects"),
    apps: t("Apps"),
    gallery: t("Gallery"),
  };
  const deskLabels: Record<StudioDesk, string> = {
    image: t("Image"),
    video: t("Video"),
    audio: t("Audio"),
  };

  return (
    <PortalHost className="studio-scope studio-portal-host">
      <div className="studio-view studio-scope" data-desk={onDesk ? "true" : undefined}>
        <header className="studio-bar" ref={bar}>
          <nav className="studio-breadcrumb" aria-label={t("Breadcrumb")}>
            <ol>
              <li>
                <button
                  type="button"
                  className="studio-breadcrumb-link"
                  onClick={() => go(STUDIO_HOME)}
                  aria-current={place.place === "home" ? "page" : undefined}
                >
                  {t("Studio")}
                </button>
              </li>
              {place.place === "project" ? (
                <li>
                  <span className="studio-breadcrumb-separator" aria-hidden>
                    /
                  </span>
                  {/* The space is under Projects; the crumb leads back to the list. */}
                  <button
                    type="button"
                    className="studio-breadcrumb-link"
                    onClick={() => go({ place: "projects", section: "films" })}
                  >
                    {placeLabels.projects}
                  </button>
                </li>
              ) : place.place === "home" || place.place === "desk" ? null : (
                <li>
                  <span className="studio-breadcrumb-separator" aria-hidden>
                    /
                  </span>
                  <span className="studio-breadcrumb-current" aria-current="page">
                    {placeLabels[location]}
                  </span>
                </li>
              )}
              {place.place === "desk" ? (
                <li>
                  <span className="studio-breadcrumb-separator" aria-hidden>
                    /
                  </span>
                  {/* The desk is the current page; its neighbours are one click
                   * away, as the tabs they used to be. */}
                  <SegmentedControl
                    value={place.desk}
                    onValueChange={(next) => go({ place: "desk", desk: next })}
                    aria-label={t("Kind of media")}
                    options={(["image", "video", "audio"] as const).map((value) => ({
                      value,
                      label: deskLabels[value],
                    }))}
                  />
                </li>
              ) : null}
            </ol>
          </nav>
          <div className="studio-section-nav">
            <SegmentedControl
              value={location}
              onValueChange={(next) =>
                go(
                  next === "projects"
                    ? { place: "projects", section }
                    : ({ place: next } as StudioPlace),
                )
              }
              aria-label={t("Studio places")}
              options={LOCATIONS.map((value) => ({ value, label: placeLabels[value] }))}
            />
          </div>
          <StudioStatus running={running} />
        </header>
        {imageFailures[0] ? (
          <div className="studio-error studio-image-failure" role="alert">
            <span>
              {t("An image could not be generated: {reason}", { reason: imageFailures[0].message })}
            </span>
            <button
              type="button"
              className="btn btn-ghost"
              onClick={() => dismissStandaloneImageFailure(imageFailures[0].id)}
            >
              {t("Dismiss")}
            </button>
          </div>
        ) : null}
        {onDesk ? <div className="studio-room stage stage-tokens">{body}</div> : body}
      </div>
    </PortalHost>
  );
}
