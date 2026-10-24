// What the person reads when the agent asks to run one of the folder's
// checks, or to let a formatter that is the project's own code format its
// edits (lots C1.3 and C1.5, ADR-0125 addendum). The runtime's `subrosa_code`
// plugin sends a short code followed by the details as JSON; this turns it
// into a sentence in the person's language. Any other description is left
// as the runtime wrote it.

import { t } from "../i18n";

/** The prefix the plugin's approval descriptions start with
 * (`APPROVAL_CODE` in `src-tauri/src/hermes/subrosa_code.py`). */
export const CHECK_APPROVAL_CODE = "subrosa-check-approval ";

type CheckApproval = {
  kind?: unknown;
  id?: unknown;
  command?: unknown;
  source?: unknown;
  folder?: unknown;
};

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

/** The description to show for an approval the runtime asks for. */
export function checkApprovalDescription(description: string): string {
  if (!description.startsWith(CHECK_APPROVAL_CODE)) {
    return description;
  }
  let details: CheckApproval;
  try {
    const parsed: unknown = JSON.parse(description.slice(CHECK_APPROVAL_CODE.length));
    details = parsed && typeof parsed === "object" ? (parsed as CheckApproval) : {};
  } catch {
    details = {};
  }
  const vars = {
    id: text(details.id),
    command: text(details.command),
    source: text(details.source),
    folder: text(details.folder),
  };
  if (!vars.id || !vars.command) {
    return t("The agent asks to run one of this folder's checks.");
  }
  if (details.kind === "format") {
    return t(
      "Let the project's own formatter format the agent's edits in {folder}. Confirming runs {command} once ({source}). Allow it always to keep it confirmed for this folder until its program or settings change.",
      vars,
    );
  }
  return t(
    "Run this folder's {id} check: {command} ({source}), in {folder}. Allow it always to keep it confirmed for this folder until what defines it changes.",
    vars,
  );
}
