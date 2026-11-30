/**
 * Plan, Build and Auto (lot C2.5), the webview's side: Rust keeps the mode
 * on the run and refuses, in Plan, every call that is not a read or the
 * plan's own file (`code::surface::modes`). The window shows the mode,
 * switches it, shows the plan and approves it.
 */

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { messageFromError } from "../errors";
import { t } from "../i18n";

export type RunModeName = "plan" | "build" | "auto";

/** What Rust says of a run's Auto (lot C8.1, `code::auto::AutoStatus`). */
export type AutoStatus = {
  /** Why Auto may not be on now, or null when it may. */
  unavailable?:
    | "no_proxy"
    | "no_sandbox"
    | "untrusted"
    | "no_key"
    | "no_run"
    | "unlocked"
    | "hard_links"
    | null;
  /** That reason as an English sentence the catalog translates. */
  unavailableSentence?: string | null;
  judged?: number;
  blocksInARow?: number;
  blocksTotal?: number;
  handedBack?: "in_a_row" | "total" | null;
  handedBackSentence?: string | null;
  /** The run's sandbox locks the checks from its next start (lot C8.1). */
  lockPendingSentence?: string | null;
  /** The net paused the run: the step, and the checks it changed. */
  paused?: [number, string[]] | null;
  pausedSentence?: string | null;
  recent?: AutoDecision[];
  /** The lot's measured gate is not met: Auto is an experiment. */
  experimental?: boolean;
  /** The run's last clean verdict (C8.1 pass 3). */
  verdict?: CleanVerdict | null;
  /** A run born of a meeting whose note was deleted, then the app restarted
   * (lot C8.4, fourth pass, b9): no word sent to it counts as the person's,
   * so Auto asks them before every action. Rust's English sentence. */
  meetingSpecLostSentence?: string | null;
};

/** Rust's sentence for a run that lost its meeting's spec, in the person's
 * language. Rust keeps it as a constant (`code::auto::MEETING_SPEC_LOST`),
 * not a `tr!`, so it is written here as well for the catalogs to hold it;
 * any other sentence Rust sends is still said, through the catalog. */
export function meetingSpecLostNote(sentence: string | null | undefined): string | null {
  if (!sentence) return null;
  return sentence === MEETING_SPEC_LOST
    ? t("The note this run came from was deleted. Auto asks you before each action in this run.")
    : t(sentence);
}

const MEETING_SPEC_LOST =
  "The note this run came from was deleted. Auto asks you before each action in this run.";

/** The project's tests run by Sub Rosa in a clean tree (C8.1 pass 3,
 * `code::auto::clean::Verdict`): the run's start, its source code alone. */
export type CleanVerdict = {
  unverifiable?: string | null;
  passed?: boolean | null;
  commands?: { command: string; exit?: number | null; passed: boolean; output: string }[];
  overlaid?: string[];
  /** The files the run changed that the clean tree took from the start. */
  leftToBase?: string[];
  leftDiff?: string | null;
  newTests?: { files: string[]; ran?: { passed: boolean } | null } | null;
  withRunFiles?: boolean;
  /** The files whose types the verdict does not vouch for, and their diff
   * (C8.1 passes 5 and 6): said whatever `passed` is. */
  typesNotVerified?: {
    files: { file: string; reason: "encoding" | "directive" | "stub" }[];
    diff?: string | null;
  } | null;
  /** The tests red at the start and red still (C8.1 pass 8): with `passed`
   * null and nothing else failed, neither a green nor a red. */
  baseRed?: string[];
  /** The base's files whose shape the run changed (C8.1 pass 8): a red. */
  shapeChanged?: string[];
  /** The system's own words when not verifiable, apart (C8.1 pass 8). */
  unverifiableDetail?: string | null;
  /** The files the verdict could not judge as they are on the disk (C8.1
   * pass 9): a red, named. */
  unjudged?: string[];
  /** The type checker's errors already there at the start (C8.1 pass 9). */
  baseRedTypes?: string[];
};

/** Red at the start (C8.1 passes 8 and 9): neither a green nor a red. */
export function redAtTheStart(verdict: CleanVerdict): boolean {
  return (
    !verdict.unverifiable &&
    verdict.passed == null &&
    ((verdict.baseRed?.length ?? 0) > 0 || (verdict.baseRedTypes?.length ?? 0) > 0)
  );
}

/** Takes the clean verdict of the chat's run; `useRunFiles` is the
 * person's answer to its card. */
export function codeAutoVerdict(sessionId: string, useRunFiles = false): Promise<CleanVerdict> {
  return invoke<CleanVerdict>("code_auto_verdict", { sessionId, useRunFiles });
}

/** Whether the verdict's card is due: it failed, and the run changed files
 * the clean tree kept from its start. */
export function offersRunFiles(verdict: CleanVerdict): boolean {
  // C8.1 pass 8: red at the start too.
  const notGreen = verdict.passed === false || redAtTheStart(verdict);
  return notGreen && !verdict.withRunFiles && (verdict.leftToBase?.length ?? 0) > 0;
}

/** The files whose types are not verified, each with its reason, translated. */
function notVerifiedFiles(verdict: CleanVerdict): string {
  return (verdict.typesNotVerified?.files ?? [])
    .map(
      ({ file, reason }) =>
        `${file} (${reason === "encoding" ? t("encoding not admitted") : reason === "stub" ? t("a type stub the run added or changed") : t("a type checker's directive present in this file (before or by the run)")})`,
    )
    .join(", ");
}

/** The verdict in a sentence, translated. Types not verified are said
 * whatever `passed` is: "the project's tests pass" never stands alone beside
 * them, and a type check that ran is never "no test" (C8.1 pass 6). */
/** At most five tests of a list, and how many more (C8.1 pass 8). */
function redList(tests: string[]): string {
  const shown = tests.slice(0, 5).join(", ");
  return tests.length > 5 ? t("{shown} and {more} more", { shown, more: tests.length - 5 }) : shown;
}

export function verdictSentence(verdict: CleanVerdict): string {
  if (verdict.unverifiable) {
    // Never shown as a green; the types not verified said too (C8.1 pass 7).
    return verdict.typesNotVerified
      ? t("Clean verdict: not verifiable ({why}), and its types are not verified: {files}.", {
          why: verdict.unverifiable,
          files: notVerifiedFiles(verdict),
        })
      : t("Clean verdict: not verifiable ({why}).", { why: verdict.unverifiable });
  }
  if ((verdict.shapeChanged?.length ?? 0) > 0) {
    return t(
      "Clean verdict: the project's tests fail: the run changes the shape of files of the base: {paths}.",
      { paths: (verdict.shapeChanged ?? []).join(", ") },
    );
  }
  if ((verdict.unjudged?.length ?? 0) > 0) {
    return t(
      "Clean verdict: the project's tests fail: the verdict could not judge {paths} as it is on the disk.",
      { paths: (verdict.unjudged ?? []).join(", ") },
    );
  }
  if (redAtTheStart(verdict)) {
    // C8.1 passes 8 and 9: neither a green nor a red, never "tests pass",
    // with the runner's reserve as the green says it.
    const baseRed = verdict.baseRed ?? [];
    const parts = [t("every test that passed at the start still passes")];
    if (baseRed.length > 0)
      parts.push(
        t("{count} already red at the start still fail: {tests}", {
          count: baseRed.length,
          tests: redList(baseRed),
        }),
      );
    if ((verdict.baseRedTypes?.length ?? 0) > 0)
      parts.push(
        t("its types were already red at the start: {count} errors, none new", {
          count: verdict.baseRedTypes?.length ?? 0,
        }),
      );
    const said = t(
      "Clean verdict: red at the start: {what}. The code under test runs inside the test runner: code that rewrites the runner's own report is not caught here.",
      { what: parts.join("; ") },
    );
    return verdict.typesNotVerified
      ? `${said} ${t("Its types are not verified: {files}.", { files: notVerifiedFiles(verdict) })}`
      : said;
  }
  if (verdict.typesNotVerified) {
    const files = notVerifiedFiles(verdict);
    if (verdict.passed === true)
      return t(
        "Clean verdict: the project's tests pass, and its types are not verified: {files}. The code under test runs inside the test runner: code that rewrites the runner's own report is not caught here.",
        { files },
      );
    if (verdict.passed === false)
      return t(
        "Clean verdict: the project's tests fail, and its types are not verified: {files}.",
        {
          files,
        },
      );
    return t("Clean verdict: the project's types are not verified: {files}.", { files });
  }
  if (verdict.passed === true)
    return t(
      "Clean verdict: the project's tests pass. The code under test runs inside the test runner: code that rewrites the runner's own report is not caught here.",
    );
  if (verdict.passed === false) return t("Clean verdict: the project's tests fail.");
  return t("Clean verdict: the project declares no test Sub Rosa runs.");
}

/** One decision of the judge, as its journal keeps it. */
export type AutoDecision = {
  at?: string;
  tool?: string;
  outcome?: "allow" | "deny" | "person" | "app" | "taint" | "untaint";
  why?: string;
  reason?: string;
  labels?: string[];
};

export type RunMode = {
  runId?: string | null;
  mode: RunModeName;
  /** The plan's file, absolute (`.subrosa/plan.md` in the run's folder). */
  planPath?: string | null;
  auto?: AutoStatus | null;
};

/** Why Auto cannot be switched on for this run, translated; null when it
 * can. A run Rust said nothing about cannot. */
export function autoBlocked(mode: RunMode): string | null {
  const auto = mode.auto;
  if (!auto) return t("Auto needs a code run: send a first message in Code mode.");
  if (auto.unavailable) {
    return auto.unavailableSentence
      ? t(auto.unavailableSentence)
      : t("Auto is not available for this run.");
  }
  return null;
}

/** The modes in their order. ⇧Tab steps between Plan and Build only:
 * Auto is a choice made with the pointer, never by a habit of the keys. */
export const MODES: RunModeName[] = ["plan", "build", "auto"];

export function codeRunMode(sessionId: string): Promise<RunMode> {
  return invoke<RunMode>("code_run_mode", { request: { sessionId } });
}

export function setCodeRunMode(
  sessionId: string,
  mode: RunModeName,
  breakLinks = false,
): Promise<RunMode> {
  return invoke<RunMode>("code_run_set_mode", { request: { sessionId, mode, breakLinks } });
}

/** What Auto does not cover, said under its button (C8.1 pass 2, D6). */
export function autoLimits(): string {
  return t(
    "Auto judges the project's tests in a clean tree: the run's start and its source code alone, without its caches, tests or configuration, its dependency folders read-only. Git hooks, the CI and the app's rules for the project stay locked. macOS only.",
  );
}

/** The mode after `mode` for ⇧Tab: Plan and Build in turn. */
export function nextMode(mode: RunModeName): RunModeName {
  return mode === "plan" ? "build" : "plan";
}

/** What the assistant is told with a message of a run in Plan mode. Model
 * instructions, not copy a person reads. */
export const PLAN_MODE_NOTE = [
  "Plan mode is on for this run: you may only read.",
  "Read with read_file and search_files. Commands, code and edits are refused,",
  "except writing the plan to .subrosa/plan.md in the working folder.",
  "Write a short, numbered plan there, then stop and say it is ready:",
  "the person reads it and approves it, which switches the run to Build.",
].join(" ");

/** The plan as Rust read it, with its print (sha-256): the person approves
 * this print, never "whatever the file holds when the click lands". */
export type PlanRead = { text: string | null; print: string | null };

export function codePlanRead(sessionId: string): Promise<PlanRead> {
  return invoke<PlanRead>("code_plan_read", { request: { sessionId } });
}

/** Approves the plan read with `print` and switches the run to Build; Rust
 * refuses (`code_plan_changed`) when the file is no longer that plan. */
export function codePlanApprove(
  sessionId: string,
  print: string,
): Promise<{ mode: RunMode; text: string }> {
  return invoke("code_plan_approve", { request: { sessionId, print } });
}

/** The message that carries an approved plan into Build: the plan itself,
 * as the person read it, so a file changed after the approval changes
 * nothing of what the assistant is told to do (audit P2, M-4). Model
 * instructions, not copy a person reads. */
export function planApprovedMessage(text: string): string {
  return [
    "The plan below is approved and the run is in Build mode.",
    "Carry it out step by step, keeping it as your todo list.",
    "It is the plan exactly as the person read and approved it: if .subrosa/plan.md now says something else, follow this one and say so.",
    "",
    "<approved-plan>",
    text.trim(),
    "</approved-plan>",
  ].join("\n");
}

/** The mode shown before Rust answers: Plan, as the service holds a run
 * whose mode it does not know (`mode_of`), so the window never shows a
 * freer mode than the one enforced. */
export const MODE_BEFORE_ANSWER: RunModeName = "plan";

/* The mode shown, shared by the session bar, the dock and the palette. */
const known = new Map<string, RunMode>();
let version = 0;
const listeners = new Set<() => void>();

/** Shows `mode` for the session everywhere (a mode Rust just answered). */
export function noteRunMode(sessionId: string, mode: RunMode) {
  changed(sessionId, mode);
}

function changed(sessionId: string, mode: RunMode) {
  known.set(sessionId, mode);
  version += 1;
  for (const listener of listeners) listener();
}

export function useRunMode(sessionId: string, active: boolean) {
  useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => version,
  );
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!active) return;
    void codeRunMode(sessionId)
      .then((mode) => changed(sessionId, mode))
      .catch(() => undefined);
  }, [sessionId, active]);
  const set = useCallback(
    async (mode: RunModeName, breakLinks = false) => {
      setError(null);
      try {
        changed(sessionId, await setCodeRunMode(sessionId, mode, breakLinks));
      } catch (cause) {
        setError(messageFromError(cause));
        throw cause;
      }
    },
    [sessionId],
  );
  return { mode: known.get(sessionId) ?? { mode: MODE_BEFORE_ANSWER }, set, error };
}
