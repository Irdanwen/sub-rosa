/**
 * The window's lease on the team's turns (lot C7.6, C7.5 pass 2): the
 * desktop reserves and sends a turn only while a window says it listens, and
 * says so for a lease of `leaseSeconds`. This is the only timer under the
 * team's code, and it renews a lease: it never reads a row, never asks a
 * state, and never starts a turn.
 *
 * The order is the rule: the listener on `june://code-team` is in place
 * first, then the lease is taken, so a turn the desktop sends because of the
 * lease always has an ear. The lease is held while a team surface is shown
 * and the app is visible; it is released (`listening: false`) when the last
 * surface goes or the app is hidden, and taken again, with the rows read
 * again by the surface, when the app comes back.
 */

import { invoke } from "../tauri";
import events from "./team-events.json";
import { startTeamTurns } from "./team-turns";

/** Renewed at a third of the lease (the desktop's own word), so two late renewals still hold. */
const RENEW_MS = Math.floor((events.leaseSeconds * 1000) / 3);

let holders = 0;
let timer: ReturnType<typeof setTimeout> | null = null;
let held = false;
/** The label of the window that holds the lease when it is not this one. */
let heldBy: string | null = null;
const watchers = new Set<() => void>();

function setHeldBy(next: string | null) {
  if (heldBy === next) return;
  heldBy = next;
  for (const watcher of watchers) watcher();
}

/** What the desktop answered: whether this window holds the lease, and, when
 * another does, its label. `null` when the call failed. */
async function say(listening: boolean): Promise<{ held: boolean; elsewhere: boolean } | null> {
  try {
    const reply = await invoke<{ listening?: boolean; heldBy?: unknown } | null>(
      events.commands.listen,
      { listening },
    );
    const by = typeof reply?.heldBy === "string" && reply.heldBy ? reply.heldBy : null;
    if (listening) setHeldBy(by);
    return { held: listening && reply?.listening !== false && by === null, elsewhere: by !== null };
  } catch {
    return null;
  }
}

/** Whether another window holds the lease now. */
export function leaseHeldElsewhere(): boolean {
  return heldBy !== null;
}

/** Calls `watcher` when the answer to [`leaseHeldElsewhere`] may have changed. */
export function watchLease(watcher: () => void): () => void {
  watchers.add(watcher);
  return () => watchers.delete(watcher);
}

function visible() {
  return typeof document === "undefined" || document.visibilityState !== "hidden";
}

function disarm() {
  if (timer) clearTimeout(timer);
  timer = null;
}

async function renew() {
  disarm();
  if (holders === 0 || !visible()) return;
  await startTeamTurns();
  const answer = await say(true);
  held = answer?.held === true;
  // Another window holds it: this one never asks again on a clock. It asks
  // when it is shown again, or when a surface mounts, which is the person's.
  if (answer?.elsewhere) return;
  if (holders > 0 && visible()) timer = setTimeout(() => void renew(), RENEW_MS);
}

async function release() {
  disarm();
  if (held) {
    held = false;
    await say(false);
  }
  setHeldBy(null);
}

function onVisibility() {
  if (holders === 0) return;
  void (visible() ? renew() : release());
}

/** A team surface is shown. Returns the function that says it is gone. */
export function holdTeamLease(): () => void {
  holders += 1;
  if (holders === 1) document.addEventListener("visibilitychange", onVisibility);
  void renew();
  let done = false;
  return () => {
    if (done) return;
    done = true;
    holders -= 1;
    if (holders === 0) {
      document.removeEventListener("visibilitychange", onVisibility);
      void release();
    }
  };
}

/** Takes the lease now and says whether the desktop heard it: the start
 * waits for this, so it never asks for a team no window listens to. */
export async function ensureTeamLease(): Promise<boolean> {
  await startTeamTurns();
  held = (await say(true))?.held === true;
  return held;
}

/** For tests. */
export function resetTeamLease() {
  disarm();
  holders = 0;
  held = false;
  heldBy = null;
  document.removeEventListener("visibilitychange", onVisibility);
}
