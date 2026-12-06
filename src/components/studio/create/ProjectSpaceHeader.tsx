// The head of a project's two spaces (ADR-0170): its name, the Create |
// Timeline switch, and the film sections it has. The same on both spaces, so
// switching between them moves nothing but the body.

import { IconChevronDownSmall } from "central-icons/IconChevronDownSmall";
import { type ReactNode, useRef, useState } from "react";
import { t } from "../../../lib/i18n";
import type { ProjectDocument } from "../../../lib/studio/projects";
import { Popover } from "../../ui/Popover";
import { SegmentedControl } from "../../ui/SegmentedControl";
import type { FilmSection, ProjectSpace } from "../studio-place";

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

export function ProjectSpaceHeader({
  name,
  space,
  document,
  made,
  unmadeHint,
  onSpace,
  onSection,
  children,
}: {
  name: string;
  space: ProjectSpace;
  document?: ProjectDocument;
  /** Whether the project exists yet: an untitled one is made by its first
   * render or its first edit, and has no film sections to open. */
  made: boolean;
  /** What makes it, said where its film sections cannot open yet. */
  unmadeHint?: string;
  onSpace: (space: ProjectSpace) => void;
  onSection: (section: FilmSection) => void;
  /** What else the space puts in its head (the timeline's saving state). */
  children?: ReactNode;
}) {
  const sectionsButton = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  return (
    <header className="studio-create-head">
      <h2 className="studio-create-name">{name}</h2>
      {children}
      <SegmentedControl
        value={space}
        onValueChange={onSpace}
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
        aria-expanded={open}
        disabled={!made}
        title={made ? undefined : (unmadeHint ?? t("The project is made by its first render."))}
        onClick={() => setOpen((current) => !current)}
      >
        {t("Film sections")}
        <IconChevronDownSmall size={14} aria-hidden />
      </button>
      <Popover
        anchorRef={sectionsButton}
        open={open}
        onClose={() => setOpen(false)}
        label={t("Film sections")}
        className="studio-create-workflow-menu"
        role="menu"
        tone="stage"
        width={240}
      >
        {filmSections(document).map((entry) => (
          <button
            key={entry.section}
            type="button"
            role="menuitem"
            className="studio-create-workflow-item"
            onClick={() => {
              setOpen(false);
              onSection(entry.section);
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
  );
}
