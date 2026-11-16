/**
 * A chat in Code mode runs in a runtime of its own (lot C4.1b, ADR-0127
 * addendum of 2026-11-15): its own jail, its run's egress proxy, stopped
 * with Code mode. Rust decides whether a chat has one and starts it
 * (`src-tauri/src/hermes_bridge/code_runtime.rs`); this module asks it.
 */

import { invoke } from "@tauri-apps/api/core";
import type { HermesBridgeConnection } from "../tauri";

export type CodeRuntimeConnection = {
  connection?: HermesBridgeConnection | null;
  runId?: string | null;
};

/** The chat's own runtime, started if it must be; `undefined` only when the
 * app answers that the chat has none (not in Code mode, an unrestricted
 * chat, no jail on this machine). Every failure is thrown, with or without
 * a code (second pass, audit D4): the message is never sent through the
 * shared runtime on a guess. */
export async function codeRuntimeConnection(
  sessionId: string,
): Promise<HermesBridgeConnection | undefined> {
  // A page without the app's bridge (a browser preview, a test of another
  // surface) has no runtime of any kind to route to.
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) return undefined;
  const answer = await invoke<CodeRuntimeConnection | undefined>("code_runtime_connect", {
    request: { sessionId },
  });
  return answer?.connection ?? undefined;
}
