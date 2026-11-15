/**
 * A code run's network (lot C4.1, ADR-0127): what its own egress proxy may
 * open, what it opened, what it refused, and "Allow for this run". Rust
 * decides (`src-tauri/src/code/egress_proxy/`); this module asks it.
 */

import { invoke } from "@tauri-apps/api/core";

/** `filtered`: the run has a proxy of its own, the only way out of its
 * jail. `unfiltered`: the session runs in the app's sandboxed runtime, whose
 * network is not filtered by run. `noSandbox`: the session runs without the
 * jail (the unrestricted mode, Windows, or a session whose runtime is not
 * known). Rust decides it from the session's mode, never from what the
 * machine could do. */
export type RunNetworkState = "filtered" | "unfiltered" | "noSandbox";

export type RunNetworkRefusal = { at: string; host: string; port: number; reason: string };

export type RunNetwork = {
  runId?: string | null;
  state: RunNetworkState;
  hosts: string[];
  opened: [string, number][];
  refusals: RunNetworkRefusal[];
  /** The run's ledger cannot be written: every connection is refused. */
  ledgerUnavailable: boolean;
  /** Rows that could not be written. */
  lost: number;
};

export function codeRunNetwork(sessionId: string): Promise<RunNetwork> {
  return invoke<RunNetwork>("code_run_network", { request: { sessionId } });
}

/** Allows `host` for the run `runId` (the one the card shows) only, never
 * beyond it; refused when that run is no longer the chat's. */
export function allowHostForRun(
  sessionId: string,
  runId: string,
  host: string,
): Promise<RunNetwork> {
  return invoke<RunNetwork>("code_run_allow_host", { request: { sessionId, runId, host } });
}
