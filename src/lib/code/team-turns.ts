/**
 * The window's side of a team turn (lot C7.6): the desktop asks for a turn
 * on `june://code-team`, the window has a model make it, then reports what
 * came back through `code_team_loop_report`.
 *
 * What lives here is the hand-over and nothing else. Which turn comes next,
 * what a reply means and what it cost are the orchestrator's: this module
 * never reads a reply, never retries, never skips a turn, and never
 * reports a turn it did not make. No clock arms here (ADR-0018): a turn
 * is an event, and a restart finds its line open in the rows.
 *
 * Making the turn is a seam, [`TeamTurnExecutor`]: a Hermes session on the
 * role's model, bound to its role by the desktop before its first prompt
 * (`code::team::guard::bind`). Until an executor is registered the window
 * cannot make a team turn, says so ([`useTeamTurnState`]), and does NOT
 * report: a report of a call that was never made would count its
 * reservation as spent.
 */

import { listen } from "@tauri-apps/api/event";
import { useSyncExternalStore } from "react";
import { messageFromError } from "../errors";
import {
  parseTurnRequest,
  TEAM_EVENT,
  type TeamTurnReport,
  type TeamTurnRequest,
  teamReport,
} from "./team";

/** What a made turn gives back. */
export type TeamTurnResult = Omit<TeamTurnReport, "lineId" | "error"> & { error?: string | null };
export type TeamTurnExecutor = (turn: TeamTurnRequest) => Promise<TeamTurnResult>;

export type TeamTurnState = {
  /** Whether this window has a way of making a team turn. */
  available: boolean;
  /** Lines this window is making a turn for now. */
  running: string[];
  /** Lines asked while no executor was registered: nothing was made. */
  unmade: string[];
  /** Events that were not a turn this build can read. */
  unreadable: number;
  /** Reports the desktop refused (a line that is no longer open). */
  refused: number;
};

/** What the desktop says when a turn is not this call's to make. */
const NOT_OURS = ["code_team_turn_taken", "code_team_turn_not_open", "code_team_turn_not_asked"];

let executor: TeamTurnExecutor | null = null;
let state: TeamTurnState = { available: false, running: [], unmade: [], unreadable: 0, refused: 0 };
const watchers = new Set<() => void>();
let stop: Promise<() => void> | null = null;

function set(next: Partial<TeamTurnState>) {
  state = { ...state, ...next };
  for (const watcher of watchers) watcher();
}

/** Registers how this window makes a team turn; `null` removes it. */
export function registerTeamTurnExecutor(next: TeamTurnExecutor | null) {
  executor = next;
  set({ available: next !== null });
}

export function teamTurnState(): TeamTurnState {
  return state;
}

export function useTeamTurnState(): TeamTurnState {
  return useSyncExternalStore(
    (watch) => {
      watchers.add(watch);
      return () => watchers.delete(watch);
    },
    () => state,
  );
}

async function make(turn: TeamTurnRequest) {
  if (!executor) {
    if (!state.unmade.includes(turn.lineId)) set({ unmade: [...state.unmade, turn.lineId] });
    return;
  }
  if (state.running.includes(turn.lineId)) return;
  set({ running: [...state.running, turn.lineId] });
  let report: TeamTurnReport;
  try {
    const made = await executor(turn);
    report = { ...made, lineId: turn.lineId, error: made.error ?? null };
  } catch (cause) {
    // A turn another call is making, or that is no longer open, is not this
    // window's to report: a report here could settle it wrongly.
    const code = (cause as { code?: unknown } | null)?.code;
    if (typeof code === "string" && NOT_OURS.includes(code)) {
      set({ running: state.running.filter((id) => id !== turn.lineId) });
      return;
    }
    // The turn may have been billed: nothing came back, and the report says
    // so, which counts the whole reservation.
    report = {
      lineId: turn.lineId,
      reply: null,
      session: null,
      costUsd: null,
      inputTokens: null,
      outputTokens: null,
      error: messageFromError(cause),
    };
  }
  try {
    await teamReport(report);
  } catch {
    set({ refused: state.refused + 1 });
  } finally {
    set({ running: state.running.filter((id) => id !== turn.lineId) });
  }
}

/** Starts listening, once for the window's life. A second call returns the
 * first's stop. */
export function startTeamTurns(): Promise<() => void> {
  stop ??= listen<unknown>(TEAM_EVENT, (event) => {
    const turn = parseTurnRequest(event.payload);
    if (!turn) {
      set({ unreadable: state.unreadable + 1 });
      return;
    }
    void make(turn);
  }).then((off) => () => {
    off();
    stop = null;
  });
  return stop;
}

/** For tests: forgets the executor, the state and the listener. */
export async function resetTeamTurns() {
  const off = stop ? await stop : null;
  off?.();
  stop = null;
  executor = null;
  state = { available: false, running: [], unmade: [], unreadable: 0, refused: 0 };
  for (const watcher of watchers) watcher();
}
