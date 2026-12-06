// The creation panel's Workflow menu for a video (ADR-0170): the ways a clip
// can be made beyond a prompt, each offered whether or not the model in hand
// can do it, so the person sees what exists and why it is out of reach,
// rather than a menu that changes under them. Pure, so the reasons are
// tested without drawing the panel.

import { t } from "../../../lib/i18n";

export type WorkflowStep = "reference" | "keyframe" | "takes" | "edit" | "extend";

export interface WorkflowOption {
  step: WorkflowStep;
  label: string;
  /** What it does, when it can. */
  hint: string;
  /** Why it cannot, when it cannot: the option is drawn greyed with it. */
  reason?: string;
}

export interface WorkflowContext {
  /** The video model chosen, by its family's name and the inputs it takes. */
  family?: { name: string; imageModel?: unknown; referenceModel?: unknown };
  /** How many video models are offered for a shot. */
  familiesOffered: number;
  /** Whether a model here restyles an existing clip. */
  editsClips: boolean;
  /** Whether a clip has been made here to continue. */
  hasClip: boolean;
}

export function videoWorkflowOptions(context: WorkflowContext): WorkflowOption[] {
  const name = context.family?.name ?? t("This model");
  const startsFromPicture = Boolean(context.family?.imageModel);
  return [
    {
      step: "reference",
      label: t("Reference"),
      hint: t("Keep a character, an object or a place the same from pictures of it."),
      reason: context.family?.referenceModel
        ? undefined
        : t("{model} does not take reference pictures.", { model: name }),
    },
    {
      step: "keyframe",
      label: t("Key image"),
      hint: t("Start the clip from a picture."),
      reason: startsFromPicture
        ? undefined
        : t("{model} cannot start from a picture.", { model: name }),
    },
    {
      step: "takes",
      label: t("Several takes"),
      hint: t("Render the same shot with other models, side by side."),
      reason: context.familiesOffered > 1 ? undefined : t("Only one video model is offered here."),
    },
    {
      step: "edit",
      label: t("Edit a clip"),
      hint: t("Restyle or enlarge a clip you already have."),
      reason: context.editsClips ? undefined : t("No model here can edit a clip."),
    },
    {
      step: "extend",
      label: t("Extend"),
      hint: t("Continue the last clip from where it ends."),
      reason: !context.hasClip
        ? t("Make a clip first: Extend continues the last one.")
        : startsFromPicture
          ? undefined
          : t("{model} cannot start from a picture.", { model: name }),
    },
  ];
}
