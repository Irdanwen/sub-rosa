/**
 * Plan, Build and Auto (lot C2.5), the webview's side: Rust keeps the mode
 * on the run and refuses, in Plan, every call that is not a read or the
 * plan's own file (`code::surface::modes`). The window shows the mode,
 * switches it, shows the plan and approves it.
 */

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { messageFromError } from "../errors";

export type RunModeName = "plan" | "build" | "auto";

export type RunMode = {
  runId?: string | null;
  mode: RunModeName;
  /** The plan's file, absolute (`.subrosa/plan.md` in the run's folder). */
  planPath?: string | null;
};

/** The modes in their order, the one ⇧Tab steps through (Auto skipped
 * until it exists). */
export const MODES: RunModeName[] = ["plan", "build", "auto"];

export function codeRunMode(sessionId: string): Promise<RunMode> {
  return invoke<RunMode>("code_run_mode", { request: { sessionId } });
}

export function setCodeRunMode(sessionId: string, mode: RunModeName): Promise<RunMode> {
  return invoke<RunMode>("code_run_set_mode", { request: { sessionId, mode } });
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

/** The message that carries an approved plan into Build. */
export const PLAN_APPROVED_MESSAGE =
  "The plan in .subrosa/plan.md is approved and the run is in Build mode. Carry it out step by step, keeping the plan as your todo list.";

/* The mode shown, shared by the session bar, the dock and the palette. */
const known = new Map<string, RunMode>();
let version = 0;
const listeners = new Set<() => void>();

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
    async (mode: RunModeName) => {
      setError(null);
      try {
        changed(sessionId, await setCodeRunMode(sessionId, mode));
      } catch (cause) {
        setError(messageFromError(cause));
        throw cause;
      }
    },
    [sessionId],
  );
  return { mode: known.get(sessionId) ?? { mode: "build" as const }, set, error };
}
