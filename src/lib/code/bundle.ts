/**
 * A code run shared as a bundle (lot C8.8, ADR-0143): one encrypted file
 * the recipient replays or resumes with `subrosa-code bundle`. Rust makes it
 * and asks where to write it (`src-tauri/src/code/bundle/`); this module
 * asks for it and returns its key, shown once.
 */

import { invoke } from "@tauri-apps/api/core";

export type SharedRun = {
  /** The person closed the save dialog: nothing was written. */
  cancelled: boolean;
  fileName?: string | null;
  /** The bundle's key: give it to the recipient by another channel. */
  key?: string | null;
  bundle?: string | null;
  completions: number;
  turns: number;
  /** The secret files left out of the bundle. */
  withheld: string[];
  /** The files that are not text, held back (the CLI's --include carries one). */
  notText: string[];
  /** How many files leave in the bundle. */
  carried: number;
  /** This device's provenance key, which the recipient passes as --signer. */
  signer?: string | null;
  fingerprint?: string | null;
};

export function shareCodeRun(runId: string): Promise<SharedRun> {
  return invoke<SharedRun>("code_bundle_share", { request: { runId } });
}
