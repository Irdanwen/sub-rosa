/**
 * The run's guards in the app (lot C1.6): a Code mode run's budget, what it
 * spent, the repetitions the runtime's plugin refused, and the full output
 * of a call the runtime kept in a file. Rust decides
 * (`src-tauri/src/code/guard/`); this module asks it and listens to it.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import type { CodeEvent } from "./events";

/** The event a guard's news arrives on (`GUARD_EVENT` in Rust). */
export const CODE_GUARD_EVENT = "subrosa://code-guard";

/** Where a chat's run stands against its guards. */
export type RunGuardStatus = {
  runId?: string | null;
  budgetUsd: number;
  spentUsd: number;
  /** The budget is reached: the assistant may call no tool. */
  reached: boolean;
  /** How the spending is known (`Metering` in Rust). */
  metering: RunMetering;
  defaultBudgetUsd: number;
  /** The guard's recent news shown as cards, kept by Rust while the chat
   * is not on screen; numbered for dismissal. */
  recent?: { id: number; event: CodeEvent }[];
};

/** `measured`: from the usage each completion reported. `estimated`: the
 * rail reports no usage, so the tokens come from the characters.
 * `unmetered` and `unpriced`: the budget is not applied. `pricesUnavailable`:
 * the price table cannot be read, completions wait for it. */
export type RunMetering = "measured" | "estimated" | "unmetered" | "unpriced" | "pricesUnavailable";

/** What Rust sends: the window shows it, and acts on nothing (steering and
 * stopping the turn are done by the app itself, whether or not the chat is
 * on screen). */
type GuardNotice = {
  sessionId: string;
  runId: string;
  events: CodeEvent[];
  status: RunGuardStatus;
};

/** What the person is shown, newest last. */
export type RunGuardCard =
  | { kind: "loop"; tool: string; count: number; stopped: boolean }
  | { kind: "budget"; spentUsd: number; budgetUsd: number }
  | { kind: "unpriced" }
  | { kind: "unmetered" }
  | { kind: "estimated" }
  | { kind: "pricesUnavailable" }
  | { kind: "messageDropped" };

const ERROR_CARDS: Record<string, RunGuardCard> = {
  budget_unenforceable: { kind: "unpriced" },
  budget_unmetered: { kind: "unmetered" },
  budget_estimated: { kind: "estimated" },
  prices_unavailable: { kind: "pricesUnavailable" },
  queued_message_dropped: { kind: "messageDropped" },
};

export function codeRunGuard(sessionId: string): Promise<RunGuardStatus> {
  return invoke<RunGuardStatus>("code_run_guard", { request: { sessionId } });
}

export function setCodeRunBudget(sessionId: string, budgetUsd: number): Promise<RunGuardStatus> {
  return invoke<RunGuardStatus>("code_run_set_budget", { request: { sessionId, budgetUsd } });
}

/** The cards a guard's events call for. */
export function cardsOf(events: CodeEvent[]): RunGuardCard[] {
  const cards: RunGuardCard[] = [];
  for (const event of events) {
    if (event.type === "loop.detected") {
      cards.push({
        kind: "loop",
        tool: event.tool,
        count: event.count,
        stopped: event.stopped,
      });
    } else if (event.type === "budget.reached") {
      cards.push({ kind: "budget", spentUsd: event.cost_usd, budgetUsd: event.budget_usd });
    } else if (event.type === "error" && event.code && ERROR_CARDS[event.code]) {
      cards.push(ERROR_CARDS[event.code]);
    }
  }
  return cards;
}

/** Cards the person dismissed, by run and number, for this app session. */
const dismissed = new Set<string>();

/** The cards of a status: its recent news, less what was dismissed, newest
 * three. */
export function cardsOfStatus(
  status: RunGuardStatus | null,
): { key: string; card: RunGuardCard }[] {
  if (!status?.recent) return [];
  const out: { key: string; card: RunGuardCard }[] = [];
  for (const { id, event } of status.recent) {
    const key = `${status.runId ?? ""}:${id}`;
    if (dismissed.has(key)) continue;
    for (const card of cardsOf([event])) out.push({ key, card });
  }
  return out.slice(-3);
}

/** A chat's run guards, kept current from Rust's news. */
export function useRunGuard(sessionId: string | null | undefined, active: boolean) {
  const [status, setStatus] = useState<RunGuardStatus | null>(null);
  const [, setDismissals] = useState(0);
  const refresh = useCallback(() => {
    if (!sessionId || !active) {
      setStatus(null);
      return;
    }
    void codeRunGuard(sessionId)
      .then(setStatus)
      .catch(() => setStatus(null));
  }, [sessionId, active]);

  useEffect(() => {
    refresh();
    if (!sessionId || !active) return;
    let unlisten: (() => void) | undefined;
    let stopped = false;
    void listen<GuardNotice>(CODE_GUARD_EVENT, (event) => {
      if (event.payload.sessionId !== sessionId) return;
      setStatus(event.payload.status);
      noteKeptOutputs(event.payload.events);
    })
      .then((stop) => {
        if (stopped) stop();
        else unlisten = stop;
      })
      .catch(() => {
        // No event bridge (a browser preview): the status alone is shown.
      });
    return () => {
      stopped = true;
      unlisten?.();
    };
  }, [refresh, sessionId, active]);

  const setBudget = useCallback(
    async (budgetUsd: number) => {
      if (!sessionId) return;
      setStatus(await setCodeRunBudget(sessionId, budgetUsd));
    },
    [sessionId],
  );
  const dismiss = useCallback((key: string) => {
    dismissed.add(key);
    setDismissals((count) => count + 1);
  }, []);

  return { status, cards: cardsOfStatus(status), setBudget, dismiss };
}

/** What the app shows of a call's kept output. */
export type FullOutput = { text: string; truncated: boolean };

/** The whole output the runtime kept for a call; `null` when there is none. */
export function codeFullOutput(toolCallId: string): Promise<FullOutput | null> {
  return invoke<FullOutput | null>("code_full_output", { request: { toolCallId } });
}

const PERSISTED_TAG = "<persisted-output>";

/* The calls whose output the runtime kept, as the run's guards heard it
 * live: a live tool row carries a summary, not the result, so it learns it
 * here (a row read back from history carries the runtime's stand-in). */
const kept = new Set<string>();
const keptListeners = new Set<() => void>();

/** Records the kept outputs among a guard's events. */
export function noteKeptOutputs(events: CodeEvent[]): void {
  let changed = false;
  for (const event of events) {
    if (event.type === "tool.output_saved" && !kept.has(event.call_id)) {
      kept.add(event.call_id);
      changed = true;
    }
  }
  if (changed) for (const listener of keptListeners) listener();
}

/** Whether the runtime kept this call's whole output, as heard live. */
export function useKeptOutput(callId: string | undefined): boolean {
  return useSyncExternalStore(
    (listener) => {
      keptListeners.add(listener);
      return () => keptListeners.delete(listener);
    },
    () => (callId ? kept.has(callId) : false),
  );
}

/** Whether a tool result is the runtime's stand-in for an output it kept in a
 * file (`tools/tool_result_storage.py`): the model read a preview only. */
export function isKeptOutput(text: string | null | undefined): boolean {
  return typeof text === "string" && text.includes(PERSISTED_TAG);
}

/** Dollars, with enough digits for a small amount. */
export function formatUsd(value: number): string {
  const decimals = value > 0 && value < 0.01 ? 4 : 2;
  return `$${value.toFixed(decimals)}`;
}
