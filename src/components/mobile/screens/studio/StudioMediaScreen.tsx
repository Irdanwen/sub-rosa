// A project's media, or the whole gallery, as a grid worked with a finger
// (ADR-0170): the same grid either way, scoped to the project when it names
// one. The renders still on their way to it are live tiles at its top; a file
// brought in from Photos or Files joins the project too.

import { useCallback, useEffect, useState } from "react";
import type { StudioNav } from "../../../../app/mobile/nav";
import { t } from "../../../../lib/i18n";
import { supportsBackgroundRemoval } from "../../../../lib/studio/catalog";
import { STUDIO_MEDIA_CHANGED_EVENT } from "../../../../lib/studio/creation-place";
import { isStudioOwned, useRunningMediaJobs } from "../../../../lib/studio/media-jobs-live";
import { getProject } from "../../../../lib/studio/projects";
import type { StudioArtifact } from "../../../../lib/studio/types";
import { projectRenderKey, useProjectRenders } from "../../../studio/create/useProjectCreation";
import { fileIntoProject, readLastProject } from "../../../studio/home/home-request";
import { useMediaCatalog } from "../../../studio/useMediaCatalog";
import { Spinner } from "../../../ui/Spinner";
import { StackHeader } from "../../StackHeader";
import { StudioGallery } from "./StudioGallery";
import { useStudioArtifacts } from "./useStudioArtifacts";
import { useStudioViewer } from "./useStudioViewer";
import "../../../studio/stage/stage.css";
import "./studio-places.css";

export function StudioMediaScreen({
  projectId,
  nav,
}: {
  /** A project's media; without one, the whole gallery. */
  projectId?: string;
  nav: StudioNav;
}) {
  const { catalog } = useMediaCatalog();
  const { artifacts, refresh } = useStudioArtifacts();
  const [name, setName] = useState<string>();
  useEffect(() => {
    if (!projectId) return;
    let cancelled = false;
    void getProject(projectId)
      .then((found) => {
        if (!cancelled) setName(found?.name ?? t("Untitled project"));
      })
      .catch(() => {
        if (!cancelled) setName(t("Untitled project"));
      });
    return () => {
      cancelled = true;
    };
  }, [projectId]);

  // What is on its way here: the project's queued rows and the synchronous
  // renders its screen asked for; in the gallery, every render the Studio
  // queued by hand.
  const forProject = useProjectRenders(projectId, projectId ? projectRenderKey(projectId) : "");
  const rows = useRunningMediaJobs();
  const pending = projectId
    ? [
        ...forProject.queued
          .filter(isStudioOwned)
          .map((row) => ({ key: row.id, label: row.prompt })),
        ...Array.from({ length: forProject.synchronous }, (_, index) => ({ key: `now-${index}` })),
      ]
    : rows.filter(isStudioOwned).map((row) => ({ key: row.id, label: row.prompt }));

  // The project a file belongs to, else the one last opened, for the panel a
  // clip continued or a prompt reused opens in.
  const toProject = useCallback(
    (mode: "image" | "video", artifact: StudioArtifact) => {
      if (projectId) {
        // A project's media is pushed over the project's screen: go back to
        // it, in the mode the hand-off needs, rather than stack a second one.
        nav.back();
        nav.replace({ view: "studio-project", mode, projectId });
        return;
      }
      nav.push({
        view: "studio-project",
        mode,
        projectId: artifact.projectIds?.[0] ?? readLastProject() ?? undefined,
      });
    },
    [nav, projectId],
  );
  const viewer = useStudioViewer({
    refresh,
    canRemoveBackground: Boolean(catalog && supportsBackgroundRemoval(catalog)),
    toProject,
  });

  const onImported = useCallback(
    async (artifact: StudioArtifact) => {
      if (!projectId) return;
      try {
        await fileIntoProject(artifact.id, { id: projectId, name: name ?? "" });
      } catch {
        // The file is in the gallery whatever happens here.
      }
      window.dispatchEvent(new Event(STUDIO_MEDIA_CHANGED_EVENT));
    },
    [projectId, name],
  );

  return (
    <div className="mobile-screen-root mobile-studio-stage stage studio-scope">
      <StackHeader
        title={projectId ? t("Media") : t("Gallery")}
        onBack={nav.back}
        backLabel={projectId ? (name ?? t("Back")) : t("Studio")}
      />
      <div className="mobile-settings-scroll mobile-studio-media">
        {artifacts === null ? (
          <div className="mobile-studio-loading">
            <Spinner />
          </div>
        ) : (
          <StudioGallery
            items={artifacts}
            projectId={projectId}
            onImported={onImported}
            onOpen={viewer.open}
            onChanged={refresh}
            onContinueShot={viewer.continueShot}
            onReusePrompt={viewer.reusePrompt}
            pending={pending}
            libraryVersion={viewer.libraryVersion}
          />
        )}
      </div>
      {viewer.viewer}
    </div>
  );
}
