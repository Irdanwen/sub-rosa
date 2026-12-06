// A project's creation screen on the phone (ADR-0170): the panels of the old
// Studio tab, Image, Video or Audio, on the stage with their Scene and Dock
// (ADR-0111), drawn in the project's creation context, so what is made here
// is filed into the project, synchronous or queued, webview awake or not.
// Under the panel, the project's media in short; the whole of it is one push
// away. "Untitled project" is made by the first render that needs it, never
// by opening the screen.

import { IconChevronRightMedium } from "central-icons/IconChevronRightMedium";
import { useCallback, useEffect, useMemo, useState } from "react";
import type { StudioNav } from "../../../../app/mobile/nav";
import { t } from "../../../../lib/i18n";
import { useArrivalMarks } from "../../../../lib/studio/arrival";
import { supportsBackgroundRemoval } from "../../../../lib/studio/catalog";
import { CreationContext } from "../../../../lib/studio/creation-place";
import { inProject } from "../../../../lib/studio/gallery-view";
import { isStudioOwned } from "../../../../lib/studio/media-jobs-live";
import type { ArtifactKind, StudioArtifact } from "../../../../lib/studio/types";
import { useProjectCreation } from "../../../studio/create/useProjectCreation";
import { useMediaCatalog } from "../../../studio/useMediaCatalog";
import { EmptyState } from "../../../ui/EmptyState";
import { Spinner } from "../../../ui/Spinner";
import { StackHeader } from "../../StackHeader";
import { type AudioMode, AudioPanel } from "./StudioAudioPanels";
import { type ImageMode, ImagePanel } from "./StudioImagePanel";
import { RecentStrip } from "./StudioLibrary";
import { type VideoHandoff, VideoPanel } from "./StudioVideoPanel";
import { useStudioArtifacts } from "./useStudioArtifacts";
import { takeVideoHandoff, useStudioViewer } from "./useStudioViewer";
import "../../../studio/stage/stage.css";
import "./studio-places.css";

type Mode = "image" | "video" | "audio";

const AUDIO_KINDS: ArtifactKind[] = ["music", "speech", "sfx"];

export function StudioProjectScreen({
  projectId,
  mode: routeMode,
  nav,
}: {
  projectId?: string;
  mode: Mode;
  nav: StudioNav;
}) {
  // The screen keeps its own mode and writes it back to the route, so Back
  // and a later return find the screen as it was left.
  const [mode, setMode] = useState<Mode>(routeMode);
  useEffect(() => setMode(routeMode), [routeMode]);
  const { catalog, error: catalogError, loading, retry } = useMediaCatalog();

  const onProject = useCallback(
    (id: string | undefined, nextMode: Mode) =>
      nav.replace(
        id
          ? { view: "studio-project", projectId: id, mode: nextMode }
          : { view: "studio-project", mode: nextMode },
      ),
    [nav],
  );
  const { project, notice, place, queued, synchronous } = useProjectCreation({
    projectId,
    mode,
    onProject,
    layout: "dock",
  });
  const id = project?.id ?? projectId;
  const switchMode = (next: Mode) => {
    setMode(next);
    nav.replace(
      id
        ? { view: "studio-project", projectId: id, mode: next }
        : { view: "studio-project", mode: next },
    );
  };

  const { artifacts, refresh } = useStudioArtifacts();
  const all = artifacts ?? [];
  const mine = useMemo(
    () => (project ? all.filter((artifact) => inProject(artifact, project.id)) : []),
    [all, project],
  );
  // A render that lands in this project rises into place in the strip once,
  // and the chime says so, by the media's own rule.
  const { arrived, observe } = useArrivalMarks();
  // An untitled screen starts from nothing, so its first render arrives; a
  // named project is first read once it is open, so its files do not.
  useEffect(() => {
    if (!artifacts) return;
    if (project) observe(mine);
    else if (!projectId) observe([]);
  }, [artifacts, project, projectId, mine, observe]);

  // The references a panel may pick: every picture, clip and track of the
  // gallery, not only this project's.
  const galleryImages = useMemo(() => all.filter((entry) => entry.kind === "image"), [all]);
  const galleryClips = useMemo(() => all.filter((entry) => entry.kind === "video"), [all]);
  const galleryTracks = useMemo(
    () => all.filter((entry) => AUDIO_KINDS.includes(entry.kind)),
    [all],
  );

  const [imageMode, setImageMode] = useState<ImageMode>("generate");
  // Bumped to draw the image panel afresh, so it reads a prompt handed to it
  // (it takes one only when it mounts).
  const [imageDraw, setImageDraw] = useState(0);
  const [audioMode, setAudioMode] = useState<AudioMode>("music");
  // A clip continued from a viewer waits here for the video panel.
  const [handoff, setHandoff] = useState<VideoHandoff>();
  useEffect(() => {
    if (mode !== "video") return;
    const waiting = takeVideoHandoff();
    if (waiting) setHandoff(waiting);
  }, [mode]);

  const viewer = useStudioViewer({
    refresh,
    canRemoveBackground: Boolean(catalog && supportsBackgroundRemoval(catalog)),
    // Already in the project: the panel changes, the screen stays, and the
    // hand-off is taken now, whether or not the mode changes.
    toProject: (next) => {
      if (next === "image") {
        setImageMode("generate");
        setImageDraw((count) => count + 1);
      } else {
        const waiting = takeVideoHandoff();
        if (waiting) setHandoff(waiting);
      }
      switchMode(next);
    },
  });

  const stripKinds: ArtifactKind[] =
    mode === "image" ? ["image"] : mode === "video" ? ["video"] : [audioMode];
  const stripItems = mine.filter((artifact) => stripKinds.includes(artifact.kind));
  const pending = [
    // The Studio's own renders only: a retouch or a workflow files its own.
    ...queued
      .filter((row) => isStudioOwned(row) && stripKinds.includes(row.kind as ArtifactKind))
      .map((row) => ({ key: row.id })),
    // A synchronous render is a picture or a narration: it is shown under
    // the kind it can be, not under every kind.
    ...(stripKinds.includes("image") || stripKinds.includes("speech")
      ? Array.from({ length: synchronous }, (_, index) => ({ key: `now-${index}` }))
      : []),
  ];

  const name = project?.name ?? t("Untitled project");
  const openMedia = project
    ? () => nav.push({ view: "studio-media", projectId: project.id })
    : undefined;

  return (
    <CreationContext.Provider value={place}>
      <div className="mobile-screen-root mobile-studio-stage stage studio-scope">
        <StackHeader
          title={name}
          onBack={nav.back}
          backLabel={t("Studio")}
          trailing={
            openMedia ? (
              <button type="button" className="mobile-studio-header-link" onClick={openMedia}>
                {t("Media")}
                <IconChevronRightMedium size={16} aria-hidden />
              </button>
            ) : undefined
          }
        />
        {notice ? (
          <p className="stage-notice mobile-studio-notice" role="status">
            {notice}
          </p>
        ) : null}
        <div className="mobile-segmented" role="tablist" aria-label={t("Kind of media")}>
          {(["image", "video", "audio"] as const).map((entry) => (
            <button
              key={entry}
              type="button"
              role="tab"
              aria-selected={mode === entry}
              className="mobile-segmented-item"
              data-active={mode === entry ? "true" : undefined}
              onClick={() => switchMode(entry)}
            >
              {entry === "image" ? t("Image") : entry === "video" ? t("Video") : t("Audio")}
            </button>
          ))}
        </div>
        <div className="mobile-settings-scroll">
          {catalogError ? (
            <EmptyState
              title={t("Studio is unavailable")}
              description={t(catalogError)}
              action={
                <button type="button" className="mobile-chip-button" onClick={retry}>
                  {t("Try again")}
                </button>
              }
            />
          ) : loading || !catalog ? (
            <div className="mobile-studio-loading">
              <Spinner />
            </div>
          ) : (
            <>
              {mode === "image" ? (
                <ImagePanel
                  key={imageDraw}
                  catalog={catalog}
                  mode={imageMode}
                  onModeChange={setImageMode}
                  galleryImages={galleryImages}
                  onGenerated={refresh}
                />
              ) : mode === "video" ? (
                <VideoPanel
                  catalog={catalog}
                  galleryImages={galleryImages}
                  galleryClips={galleryClips}
                  galleryTracks={galleryTracks}
                  onGenerated={refresh}
                  handoff={handoff}
                  onHandoffApplied={() => setHandoff(undefined)}
                />
              ) : (
                <AudioPanel
                  catalog={catalog}
                  mode={audioMode}
                  onModeChange={setAudioMode}
                  onGenerated={refresh}
                  galleryTracks={galleryTracks}
                />
              )}
              <RecentStrip
                items={stripItems}
                kind={stripKinds[0]}
                title={t("Media")}
                onOpen={(artifact: StudioArtifact) => viewer.open(artifact, stripItems)}
                onSeeAll={openMedia}
                pending={pending}
                arrived={arrived}
              />
              <p className="mobile-studio-elsewhere">
                {t("This project's timeline opens in the Studio on the computer.")}
              </p>
            </>
          )}
        </div>
        {viewer.viewer}
      </div>
    </CreationContext.Provider>
  );
}
