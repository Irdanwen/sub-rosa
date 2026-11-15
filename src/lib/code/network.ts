/**
 * A code run's network (lot C4.1, ADR-0127): what its own egress proxy may
 * open, what it opened, what it refused, and "Allow for this run". Rust
 * decides (`src-tauri/src/code/egress_proxy/`); this module asks it.
 */

import { invoke } from "@tauri-apps/api/core";

/** `filtered`: the run has a proxy of its own, the only way out of its
 * jail. `unfiltered`: jailed, but its network is the app runtime's, not
 * filtered by run. `noSandbox`: no jail at all (Windows, unrestricted). */
export type RunNetworkState = "filtered" | "unfiltered" | "noSandbox";

export type RunNetworkRefusal = { at: string; host: string; port: number; reason: string };

export type RunNetwork = {
  runId?: string | null;
  state: RunNetworkState;
  hosts: string[];
  opened: [string, number][];
  refusals: RunNetworkRefusal[];
};

export function codeRunNetwork(sessionId: string): Promise<RunNetwork> {
  return invoke<RunNetwork>("code_run_network", { request: { sessionId } });
}

/** Allows `host` for this run only, never beyond it. */
export function allowHostForRun(sessionId: string, host: string): Promise<RunNetwork> {
  return invoke<RunNetwork>("code_run_allow_host", { request: { sessionId, host } });
}
