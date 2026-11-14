import { invoke } from "@tauri-apps/api/core";

/**
 * The notice that a process a sandboxed session started could not be
 * stopped (ADR-0140, addendum 2026-11-10). The app keeps what it left and
 * tries again before the next sandboxed session starts; this only says so.
 */
export const JAIL_SURVIVOR_EVENT = "subrosa://jail-survivor";

export async function jailSurvivorNotice(): Promise<boolean> {
  return invoke<boolean>("hermes_jail_survivor_notice");
}

export async function dismissJailSurvivorNotice(): Promise<void> {
  return invoke<void>("dismiss_hermes_jail_survivor_notice");
}
