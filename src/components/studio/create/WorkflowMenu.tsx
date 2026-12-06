import { IconChevronDownSmall } from "central-icons/IconChevronDownSmall";
import { useRef, useState } from "react";
import { t } from "../../../lib/i18n";
import { Popover } from "../../ui/Popover";
import type { WorkflowOption, WorkflowStep } from "./video-workflow";

/** The Workflow menu of a creation panel: every way to make the clip, the
 * ones out of reach greyed with their reason under them. */
export function WorkflowMenu({
  options,
  onChoose,
}: {
  options: WorkflowOption[];
  onChoose: (step: WorkflowStep) => void;
}) {
  const anchor = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  return (
    <>
      <button
        ref={anchor}
        type="button"
        className="btn btn-secondary studio-create-workflow"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((current) => !current)}
      >
        {t("Workflow")}
        <IconChevronDownSmall size={14} aria-hidden />
      </button>
      <Popover
        anchorRef={anchor}
        open={open}
        onClose={() => setOpen(false)}
        label={t("Workflow")}
        role="menu"
        tone="stage"
        width={300}
        className="studio-create-workflow-menu"
      >
        {options.map((option) => (
          <button
            key={option.step}
            type="button"
            role="menuitem"
            className="studio-create-workflow-item"
            aria-disabled={option.reason ? "true" : undefined}
            onClick={() => {
              if (option.reason) return;
              setOpen(false);
              onChoose(option.step);
            }}
          >
            <span className="studio-create-workflow-label">{option.label}</span>
            <span className="studio-create-workflow-hint">{option.reason ?? option.hint}</span>
          </button>
        ))}
      </Popover>
    </>
  );
}
