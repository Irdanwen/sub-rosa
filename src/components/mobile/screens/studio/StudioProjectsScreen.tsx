// The Studio's projects on the phone (ADR-0170): one card per project, its
// newest picture, how many files it holds, and when it last changed. A new
// project is made by its first render, never by this button: it opens an
// untitled creation screen, and leaving it empty leaves nothing behind.

import { IconPlusMedium } from "central-icons/IconPlusMedium";
import { useEffect, useMemo, useState } from "react";
import type { StudioNav } from "../../../../app/mobile/nav";
import { useArtifactThumbnail } from "../../../../lib/artifact-media";
import { t } from "../../../../lib/i18n";
import { inProject } from "../../../../lib/studio/gallery-view";
import { listProjects, type ProjectSummary } from "../../../../lib/studio/projects";
import type { StudioArtifact } from "../../../../lib/studio/types";
import { offeredProjects } from "../../../studio/home/home-request";
import { EmptyState } from "../../../ui/EmptyState";
import { Spinner } from "../../../ui/Spinner";
import { StackHeader } from "../../StackHeader";
import { formatNoteTime } from "../NoteRow";
import { useStudioArtifacts } from "./useStudioArtifacts";
import "../../../studio/stage/stage.css";
import "./studio-places.css";

export function StudioProjectsScreen({ nav }: { nav: StudioNav }) {
  const [projects, setProjects] = useState<ProjectSummary[] | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let cancelled = false;
    void listProjects()
      .then((listed) => {
        if (!cancelled) setProjects(offeredProjects(listed));
      })
      .catch(() => {
        if (!cancelled) {
          setProjects([]);
          setFailed(true);
        }
      });
    return () => {
      cancelled = true;
    };
  }, []);
  const { artifacts } = useStudioArtifacts();

  return (
    <div className="mobile-screen-root mobile-studio-stage stage studio-scope">
      <StackHeader
        title={t("Projects")}
        onBack={nav.back}
        backLabel={t("Studio")}
        trailing={
          <button
            type="button"
            className="mobile-studio-header-link"
            onClick={() => nav.push({ view: "studio-project", mode: "image" })}
          >
            <IconPlusMedium size={16} aria-hidden />
            {t("New project")}
          </button>
        }
      />
      <div className="mobile-settings-scroll">
        {projects === null ? (
          <div className="mobile-studio-loading">
            <Spinner />
          </div>
        ) : projects.length === 0 ? (
          <EmptyState
            title={failed ? t("The projects could not be read.") : t("No projects yet")}
            description={t(
              "A project is made by its first render: open Image, Video or Audio and generate.",
            )}
          />
        ) : (
          <ul className="mobile-studio-projects">
            {projects.map((project) => (
              <li key={project.id}>
                <ProjectCard
                  project={project}
                  files={artifacts ?? []}
                  onOpen={() =>
                    nav.push({ view: "studio-project", projectId: project.id, mode: "image" })
                  }
                />
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}

function ProjectCard({
  project,
  files,
  onOpen,
}: {
  project: ProjectSummary;
  files: StudioArtifact[];
  onOpen: () => void;
}) {
  const mine = useMemo(
    () => files.filter((file) => inProject(file, project.id)),
    [files, project.id],
  );
  // The newest picture or clip stands for the project; a project of sounds
  // only has none, and shows its ground.
  const cover = mine.find((file) => file.kind === "image" || file.kind === "video") ?? null;
  const thumbnail = useArtifactThumbnail(cover);
  const count = mine.length === 1 ? t("1 file") : t("{count} files", { count: mine.length });
  return (
    <button type="button" className="mobile-studio-project" onClick={onOpen}>
      <span className="mobile-studio-project-cover" aria-hidden>
        {thumbnail?.kind === "still" ? <img src={thumbnail.src} alt="" /> : null}
      </span>
      <span className="mobile-studio-project-body">
        <span className="mobile-studio-project-name">{project.name}</span>
        <span className="mobile-studio-project-meta">
          {count} · {formatNoteTime(project.updatedAt)}
        </span>
      </span>
    </button>
  );
}
