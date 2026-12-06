// A project's creation space (ADR-0170): the creation panel on the left,
// Image, Video or Audio, and the project's media in the middle, where every
// render made here lands and opens in the black viewer. The panel is the
// desks' own screens, drawn as a panel by the creation context; the media is
// the gallery, scoped to the project.
//
// "Untitled project" is made by the first render that needs it (a render
// handed to the queue, a file saved, a file brought in), never by opening
// the space: leaving an empty space leaves nothing behind.

import { useCallback, useState } from "react";
import { supportsBackgroundRemoval } from "../../../lib/studio/catalog";
import { t } from "../../../lib/i18n";
import { CreationContext } from "../../../lib/studio/creation-place";
import type { MediaCatalog } from "../../../lib/studio/types";
import { SegmentedControl } from "../../ui/SegmentedControl";
import { AudioStudio } from "../AudioStudio";
import { DeskTools } from "../desk/StudioDesk";
import { ImageStudio } from "../ImageStudio";
import { StudioGalleryDesktop } from "../StudioGalleryDesktop";
import type { ChainShot } from "../../../lib/studio/chain";
import type { CreateMode, StudioPlace } from "../studio-place";
import { VideoStudio } from "../VideoStudio";
import { ProjectSpaceHeader } from "./ProjectSpaceHeader";
import { useProjectCreation } from "./useProjectCreation";
import "./create.css";

type ImageCreateTool = "create" | "upscale" | "cutout";

export function CreationSpace({
  projectId,
  mode,
  catalog,
  onPlace,
  onAssembleChain,
}: {
  projectId?: string;
  mode: CreateMode;
  catalog: MediaCatalog;
  /** Goes elsewhere, or names this space's project once it is made. */
  onPlace: (place: StudioPlace) => void;
  /** Hands a chain of shots to this project's timeline. */
  onAssembleChain?: (cuts: ChainShot[], projectId: string | undefined) => void;
}) {
  const cutoutAvailable = supportsBackgroundRemoval(catalog);
  const [chosenTool, setImageTool] = useState<ImageCreateTool>("create");
  const imageTool = chosenTool === "cutout" && !cutoutAvailable ? "create" : chosenTool;

  // The project named by the place, made by the first render that needs it,
  // and what is still rendering for it (shared with the phone).
  const onProject = useCallback(
    (id: string | undefined, nextMode: CreateMode) =>
      onPlace(
        id
          ? { place: "project", projectId: id, mode: nextMode }
          : { place: "project", mode: nextMode },
      ),
    [onPlace],
  );
  const { project, notice, place, queued, synchronous } = useProjectCreation({
    projectId,
    mode,
    onProject,
  });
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
        <ProjectSpaceHeader
          name={name}
          space="create"
          document={project?.document}
          made={!unmade}
          onSpace={(next) => {
            if (next !== "timeline") return;
            // An untitled project's timeline is made by its first edit.
            onPlace({
              place: "project",
              projectId: project?.id ?? projectId,
              mode,
              space: "timeline",
            });
          }}
          onSection={(section) => {
            if (!project) return;
            onPlace({
              place: "projects",
              section: "films",
              open: { projectId: project.id, section },
            });
          }}
        />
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
              <VideoStudio
                catalog={catalog}
                onAssembleChain={
                  onAssembleChain
                    ? (cuts) => onAssembleChain(cuts, project?.id ?? projectId)
                    : undefined
                }
              />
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
