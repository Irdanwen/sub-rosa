/**
 * The window's way of making a team turn (lot C7.6): the desktop makes it.
 * The window hands the turn back to `code_team_turn`, which runs the role's
 * model in the app's own process (the runtime a chat in Code mode runs on,
 * its jail, guard, egress filter and rules) and answers what to report: the
 * reply and the cost it read, or no cost when it is not known.
 *
 * This module decides nothing and keeps no turn: it is registered once the
 * desktop says it can make turns (`code_team_turn_ready`), and what a turn
 * is, is the loop's.
 */

import { invoke } from "../tauri";
import events from "./team-events.json";
import { registerTeamTurnExecutor, type TeamTurnExecutor } from "./team-turns";

const COMMANDS = events.commands;

/** The window hands back the line's id and nothing else: the desktop rebuilds
 * the turn from its registry and never believes a window about it. */
export const commandExecutor: TeamTurnExecutor = (turn) =>
  invoke<Awaited<ReturnType<TeamTurnExecutor>>>(COMMANDS.turn, { lineId: turn.lineId });

/** Asks the desktop whether it can make turns, and registers the executor if
 * it can. Says whether it did. A desktop that cannot (no agent runtime in the
 * app, no jail) leaves the window with no executor, and so with no start. */
export async function installCommandExecutor(): Promise<boolean> {
  try {
    const ready = await invoke<boolean>(COMMANDS.ready);
    if (ready) registerTeamTurnExecutor(commandExecutor);
    return ready === true;
  } catch {
    return false;
  }
}
