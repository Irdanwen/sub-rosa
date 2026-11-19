/**
 * A code run's provenance journal (lot C8.2, ADR-0131): its lines chained
 * by hash and signed by this device's key at the end of the run and at each
 * commit. Rust verifies it (`src-tauri/src/code/provenance/`); this module
 * asks for the verdict.
 */

import { invoke } from "@tauri-apps/api/core";

/** `verified`: chain, signature by a key this device lists, nothing lost,
 * after a commit its diff, and the run in the jail. `verified_outside_jail`:
 * all that, but the journal does not say the run worked in the jail (this
 * device's own trust does not hold for it). `unverified`: anything else,
 * said by `code`. `none`: the run has no journal. */
export type RunProvenanceState = "verified" | "verified_outside_jail" | "unverified" | "none";

export type RunProvenance = {
  runId?: string | null;
  state: RunProvenanceState;
  /** The verifier's code of the first fault, when not verified. */
  code?: string | null;
  lines: number;
  checkpoints: number;
  completions: number;
  /** Carpe Diem returns no attestation receipt per completion. */
  receiptsAbsent: boolean;
  commit?: string | null;
  engine?: string | null;
  mode?: string | null;
  models?: string[];
  permissions?: number;
  /** What the journal does not record by design (`app_run`). */
  partial?: string[];
};

export function codeRunProvenance(sessionId: string): Promise<RunProvenance> {
  return invoke<RunProvenance>("code_run_provenance", { request: { sessionId } });
}
