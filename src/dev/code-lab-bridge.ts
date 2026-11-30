/**
 * The code lab's fake Tauri bridge (lot C2): enough of `invoke` and `listen`
 * for the Code mode surfaces to run in a plain browser, on the model of
 * `note-lab.tsx`, with a folder that lives in memory. Every command the
 * surfaces send is recorded in `window.__codeLab.calls`, so the Playwright
 * journeys (`e2e/code/`) can say what the person's gesture asked of Rust.
 * Not shipped: `code-lab.html` is not a build input.
 */

export type LabCall = { cmd: string; args: Record<string, unknown> };
export type LabHandler = (args: Record<string, unknown>) => unknown | Promise<unknown>;

type LabState = {
  calls: LabCall[];
  handlers: Map<string, LabHandler>;
  emit: (event: string, payload: unknown) => void;
  /** Sends `message` down a channel the page gave a command. */
  send: (channel: unknown, message: unknown) => void;
};

declare global {
  interface Window {
    __codeLab?: LabState;
  }
}

const callbacks = new Map<number, (payload: unknown) => void>();
const listeners = new Map<string, number[]>();
let nextCallbackId = 1;

function emit(eventName: string, payload: unknown) {
  for (const id of listeners.get(eventName) ?? []) {
    callbacks.get(id)?.({ event: eventName, id, payload });
  }
}

const channelIndex = new Map<number, number>();

/** A channel's messages, numbered in order as Tauri numbers them. */
function send(channel: unknown, message: unknown) {
  const id = (channel as { id?: number } | null)?.id;
  if (typeof id !== "number") return;
  const index = channelIndex.get(id) ?? 0;
  channelIndex.set(id, index + 1);
  callbacks.get(id)?.({ index, message });
}

export function installLabBridge(handlers: Record<string, LabHandler>): LabState {
  const state: LabState = { calls: [], handlers: new Map(Object.entries(handlers)), emit, send };
  window.__codeLab = state;
  const internals = {
    transformCallback(cb: (payload: unknown) => void) {
      const id = nextCallbackId++;
      callbacks.set(id, cb);
      return id;
    },
    unregisterCallback(id: number) {
      callbacks.delete(id);
    },
    convertFileSrc(path: string) {
      return path;
    },
    async invoke(cmd: string, args: Record<string, unknown> = {}) {
      if (cmd === "plugin:event|listen") {
        const eventName = args.event as string;
        const handler = args.handler as number;
        listeners.set(eventName, [...(listeners.get(eventName) ?? []), handler]);
        // Recorded, so a test can say what was in place before a command.
        state.calls.push({ cmd: "plugin:event|listen", args: { event: eventName } });
        return handler;
      }
      if (cmd === "plugin:event|unlisten") return null;
      state.calls.push({ cmd, args });
      const handler = state.handlers.get(cmd);
      if (!handler) throw new Error(`unmocked command: ${cmd}`);
      return handler(args);
    },
  };
  const target = window as unknown as Record<string, unknown>;
  target.__TAURI_INTERNALS__ = internals;
  target.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener(event: string, eventId: number) {
      listeners.set(
        event,
        (listeners.get(event) ?? []).filter((id) => id !== eventId),
      );
    },
  };
  return state;
}
