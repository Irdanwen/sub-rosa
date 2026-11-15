import "../../../styles/code-modes.css";
import { useState } from "react";
import { MODES, type RunModeName, useRunMode } from "../../../lib/code/modes";
import { openDock } from "../../../lib/code/dock";
import { t } from "../../../lib/i18n";

/**
 * Plan, Build and Auto in the session bar (lot C2.5), beside the run's
 * budget: the run bar of the plan. Plan reads only and writes its plan;
 * Build is the code rules; Auto is offered but refused, and says why, until
 * its action judge and the egress proxy exist (lot C8.1). ⇧Tab switches
 * between Plan and Build (lot C2.7).
 */

function label(mode: RunModeName): string {
  switch (mode) {
    case "plan":
      return t("Plan");
    case "build":
      return t("Build");
    default:
      return t("Auto");
  }
}

function hint(mode: RunModeName): string {
  switch (mode) {
    case "plan":
      return t("The assistant only reads, and writes its plan for you to approve");
    case "build":
      return t("The assistant works under your code rules");
    default:
      return t("Not available yet: Auto needs an action judge and the egress proxy");
  }
}

export function ModeSwitch({ sessionId }: { sessionId: string }) {
  const { mode, set, error } = useRunMode(sessionId, true);
  const [autoNote, setAutoNote] = useState(false);
  return (
    <span className="code-modes">
      {/* biome-ignore lint/a11y/useSemanticElements: a segmented control */}
      <span className="code-modes-group" role="radiogroup" aria-label={t("Run mode")}>
        {MODES.map((name) => (
          <button
            key={name}
            type="button"
            role="radio"
            className="code-modes-option"
            aria-checked={mode.mode === name}
            aria-disabled={name === "auto" ? true : undefined}
            title={hint(name)}
            onClick={() => {
              if (name === "auto") {
                setAutoNote((shown) => !shown);
                return;
              }
              setAutoNote(false);
              void set(name)
                .then(() => {
                  if (name === "plan") openDock("plan");
                })
                .catch(() => undefined);
            }}
          >
            {label(name)}
          </button>
        ))}
      </span>
      {autoNote ? (
        <span className="code-modes-note" role="status">
          {t("Auto is not available yet: it needs an action judge and the egress proxy.")}
        </span>
      ) : null}
      {error ? (
        <span className="code-modes-note" data-tone="danger" role="alert">
          {error}
        </span>
      ) : null}
    </span>
  );
}
