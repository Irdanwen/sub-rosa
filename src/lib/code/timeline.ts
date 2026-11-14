/**
 * The run's timeline in the app (lot C2.3): its steps (ADR-0124, recorded
 * by Rust and read with `code_timeline_list`), folded into what the rail
 * shows, and the gestures that go back (`code_timeline_restore` for the
 * folder, the runtime's `/undo` for the conversation).
 *
 * The rail folds two things:
 * - **quiet steps**: steps that show no file in a row, the timeline's known
 *   noise (a call that changed nothing visible while a path stayed hidden is
 *   a partial step of its own, `repeats` counting the next ones), become one
 *   line that says how many calls they stand for;
 * - **undone steps**: what a rewind took away. The folder after a rewind to
 *   `m` is the folder after `m`, so the steps that stand are the chain that
 *   leads to the last step; every other step is undone, shown folded and
 *   struck, and can be restored (a rewind to the last step of its run).
 */

import { invoke } from "@tauri-apps/api/core";
import type { StepAttribution } from "./events";

export type TimelineAttribution = StepAttribution | "start";

export type TimelineStep = {
  n: number;
  attribution: TimelineAttribution;
  toolCallId?: string;
  toolName?: string;
  strategy?: string;
  tree: string;
  files: string[];
  uncertain?: string[];
  rewoundTo?: number;
  costUsd?: number;
  at: string;
};

export type TimelineUncertainty = {
  path: string;
  why: string;
  caught_up?: boolean;
  caughtUp?: boolean;
  partial?: boolean;
  more?: number;
};

export type CodeRunRow = {
  id: string;
  folder: string;
  sessionId?: string | null;
  budgetUsd?: number | null;
  spentUsd?: number | null;
};

export type CodeTimeline = {
  run: CodeRunRow | null;
  steps: TimelineStep[];
  live: boolean;
  reasons?: Record<string, TimelineUncertainty[]>;
  repeats?: Record<string, number>;
};

export type RewindReport = {
  to: number;
  step?: number | null;
  restored: string[];
  removed: string[];
  keptByHand: string[];
  keptUncertain: string[];
  refused: string[];
  gone: string[];
  backgroundAlive?: boolean | null;
  notSeen?: { path: string; why: string }[];
  changedSince?: string[];
  keptInStore?: string[];
  /** For each name kept in the store, the id that puts it back. */
  keptIds?: Record<string, string>;
  interrupted?: string | null;
  nestedRepositories?: string[];
  renamedBack?: string[];
  nestedGitMissing?: string[];
  foreignGit?: string[];
  foreignGitNote?: string | null;
  keptLate?: string[];
  lateUnproven?: string[];
  emptyFoldersUnknown?: boolean;
  asideChanged?: string[];
  notSettled?: string[];
  differsFromCommit?: string[];
  differsFromCommitNote?: string | null;
  unreadIndex?: string[];
  unreadIndexNote?: string | null;
  movedRepos?: string[];
  movedReposNote?: string | null;
  keptMovedRepo?: string[];
};

/** Puts back a version a rewind kept aside in the timeline (its id). */
export function restoreKept(sessionId: string, kept: string): Promise<{ restored: string }> {
  return invoke("code_timeline_restore_kept", { request: { sessionId, kept } });
}

/** Sets aside the records of stopped rewinds that cannot be read, so the
 * folder's rewind works again. */
export function setAsideJournals(sessionId: string): Promise<{ setAside: string[] }> {
  return invoke("code_timeline_set_aside_journal", { request: { sessionId } });
}

/** The error code a refusal carries, when it says one. */
export function errorCode(cause: unknown): string | null {
  const code = (cause as { code?: unknown } | null)?.code;
  return typeof code === "string" ? code : null;
}

export function codeTimeline(sessionId: string): Promise<CodeTimeline> {
  return invoke<CodeTimeline>("code_timeline_list", { request: { sessionId } });
}

export function rewindCode(
  sessionId: string,
  step: number,
  includeUncertain: boolean,
): Promise<RewindReport> {
  return invoke<RewindReport>("code_timeline_restore", {
    request: { sessionId, step, includeUncertain },
  });
}

/** The steps whose changes stand: the chain from the start to the last
 * step, a rewind to `m` standing for what stood after `m`. */
export function standingSteps(steps: TimelineStep[]): Set<number> {
  const chains = new Map<number, number[]>();
  chains.set(0, []);
  const sorted = [...steps].sort((a, b) => a.n - b.n);
  let last = 0;
  for (const step of sorted) {
    if (step.attribution === "start") {
      chains.set(step.n, []);
    } else if (step.attribution === "rewind" && step.rewoundTo !== undefined) {
      chains.set(step.n, chains.get(step.rewoundTo) ?? []);
    } else {
      const previous = chains.get(last) ?? [];
      chains.set(step.n, [...previous, step.n]);
    }
    last = step.n;
  }
  return new Set(chains.get(last) ?? []);
}

/** A step shows nothing: no file, and it is a call's or a background
 * process's (the timeline's partial steps). */
export function isQuiet(step: TimelineStep): boolean {
  return (
    step.files.length === 0 && (step.attribution === "tool" || step.attribution === "background")
  );
}

export type RailItem =
  | { kind: "start"; step: TimelineStep }
  | { kind: "step"; step: TimelineStep; partial: boolean; uncertain: boolean }
  | { kind: "quiet"; steps: TimelineStep[]; calls: number }
  | { kind: "rewind"; step: TimelineStep }
  | {
      kind: "undone";
      steps: TimelineStep[];
      /** Restoring them is a rewind to this step. */
      restoreTo: number;
    };

function isPartial(step: TimelineStep, reasons: CodeTimeline["reasons"]): boolean {
  return (reasons?.[String(step.n)] ?? []).some((reason) => reason.partial);
}

/** What the rail shows, in order. */
export function railItems(
  timeline: Pick<CodeTimeline, "steps" | "reasons" | "repeats">,
): RailItem[] {
  const steps = [...timeline.steps].sort((a, b) => a.n - b.n);
  const standing = standingSteps(steps);
  const items: RailItem[] = [];
  for (const step of steps) {
    const previous = items[items.length - 1];
    if (step.attribution === "start") {
      items.push({ kind: "start", step });
      continue;
    }
    if (step.attribution === "rewind") {
      items.push({ kind: "rewind", step });
      continue;
    }
    if (!standing.has(step.n)) {
      if (previous?.kind === "undone") {
        previous.steps.push(step);
        previous.restoreTo = step.n;
      } else {
        items.push({ kind: "undone", steps: [step], restoreTo: step.n });
      }
      continue;
    }
    if (isQuiet(step)) {
      const calls = 1 + (timeline.repeats?.[String(step.n)] ?? 0);
      if (previous?.kind === "quiet") {
        previous.steps.push(step);
        previous.calls += calls;
      } else {
        items.push({ kind: "quiet", steps: [step], calls });
      }
      continue;
    }
    items.push({
      kind: "step",
      step,
      partial: isPartial(step, timeline.reasons),
      uncertain: (step.uncertain ?? []).length > 0,
    });
  }
  return items;
}

/** The steps after `n` that stand and hold uncertain changes: a rewind to
 * `n` keeps those unless it is asked to include them. */
export function uncertainAfter(steps: TimelineStep[], n: number): string[] {
  const standing = standingSteps(steps);
  const files = new Set<string>();
  for (const step of steps) {
    if (step.n > n && standing.has(step.n)) {
      for (const file of step.uncertain ?? []) files.add(file);
    }
  }
  return [...files];
}

/** The run's cost up to a step, from what each step says it cost. */
export function costUpTo(steps: TimelineStep[], n: number): number {
  return steps.filter((step) => step.n <= n).reduce((sum, step) => sum + (step.costUsd ?? 0), 0);
}
