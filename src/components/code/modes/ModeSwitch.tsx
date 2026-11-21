import "../../../styles/code-modes.css";
import { useState } from "react";
import { openDock } from "../../../lib/code/dock";
import {
  autoBlocked,
  autoLimits,
  MODES,
  type RunModeName,
  useRunMode,
} from "../../../lib/code/modes";
import { t } from "../../../lib/i18n";

/**
 * Plan, Build and Auto in the session bar (lot C2.5), beside the run's
 * budget: the run bar of the plan. Plan reads only and writes its plan;
 * Build is the code rules; Auto is the rules with a judge, in a TEE,
 * answering what they would ask you (lot C8.1, ADR-0141). Auto is offered
 * only when Rust says it may be on (the run's network filter, a sandbox, a
 * trusted project, a key), and says why not otherwise. ⇧Tab switches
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
      return t("Your code rules, with a judge that answers what they would ask you");
  }
}

export function ModeSwitch({ sessionId }: { sessionId: string }) {
  const { mode, set, error } = useRunMode(sessionId, true);
  const [autoNote, setAutoNote] = useState(false);
  const blocked = autoBlocked(mode);
  const auto = mode.auto;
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
            aria-disabled={name === "auto" && blocked ? true : undefined}
            title={name === "auto" && blocked ? blocked : hint(name)}
            onClick={() => {
              if (name === "auto" && blocked) {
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
      {mode.mode === "auto" && auto?.experimental ? (
        <span className="code-modes-chip" title={t("Auto has not met its measured gate yet")}>
          {t("Experiment")}
        </span>
      ) : null}
      {autoNote && blocked ? (
        <span className="code-modes-note" role="status">
          {blocked}
        </span>
      ) : null}
      {auto?.unavailable === "hard_links" && (autoNote || mode.mode === "auto") ? (
        <span className="code-modes-note" data-tone="warning" role="status">
          {mode.mode === "auto" && auto.unavailableSentence
            ? `${t(auto.unavailableSentence)} `
            : null}
          <button
            type="button"
            className="code-modes-link"
            onClick={() => {
              setAutoNote(false);
              void set("auto", true).catch(() => undefined);
            }}
          >
            {t("Break the links and switch Auto on")}
          </button>
        </span>
      ) : null}
      {mode.mode === "auto" || autoNote ? (
        <span className="code-modes-note" data-role="limits">
          {autoLimits()}
        </span>
      ) : null}
      {mode.mode === "auto" && auto?.handedBackSentence ? (
        <span className="code-modes-note" data-tone="warning" role="status">
          {t(auto.handedBackSentence)}
        </span>
      ) : null}
      {mode.mode === "auto" && auto?.pausedSentence ? (
        <span className="code-modes-note" data-tone="danger" role="status">
          {t(auto.pausedSentence)}
        </span>
      ) : null}
      {mode.mode === "auto" && auto?.lockPendingSentence ? (
        <span className="code-modes-note" role="status">
          {t(auto.lockPendingSentence)}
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
