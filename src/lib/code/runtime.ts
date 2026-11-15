/**
 * A chat in Code mode runs in a runtime of its own (lot C4.1b, ADR-0127
 * addendum of 2026-11-15): its own jail, its run's egress proxy, stopped
 * with Code mode. Rust decides whether a chat has one and starts it
 * (`src-tauri/src/hermes_bridge/code_runtime.rs`); this module asks it.
 */

import { invoke } from "@tauri-apps/api/core";
import { errorCode } from "../errors";
import type { HermesBridgeConnection } from "../tauri";

export type CodeRuntimeConnection = {
  connection?: HermesBridgeConnection | null;
  runId?: string | null;
};

/** The chat's own runtime, started if it must be; `undefined` when the chat
 * has none (not in Code mode, an unrestricted chat, no jail on this
 * machine). A refusal the app gives (two Code mode chats already run, the
 * jail could not be set up) is thrown: the message is not sent through the
 * shared runtime instead. */
export async function codeRuntimeConnection(
  sessionId: string,
): Promise<HermesBridgeConnection | undefined> {
  try {
    const answer = await invoke<CodeRuntimeConnection | undefined>("code_runtime_connect", {
      request: { sessionId },
    });
    return answer?.connection ?? undefined;
  } catch (err) {
    // The app answered with a refusal: it holds. Anything else (no such
    // command in this shell) means no runtime of its own.
    if (errorCode(err)) throw err;
    return undefined;
  }
}
