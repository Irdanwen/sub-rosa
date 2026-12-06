/**
 * The renders in flight, as the Studio surfaces see them.
 *
 * An observer, not a poll (ADR-0018): the durable state is the `media_jobs`
 * rows Rust keeps, and this hook only listens to the event those rows already
 * emit, plus one snapshot on mount and whenever the app comes back to the
 * foreground - iOS freezes the webview and events do not queue up, so a row
 * that finished in the background is read again rather than waited for.
 * Nothing here calls upstream, and nothing here runs on a timer.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState, useSyncExternalStore } from "react";
import { MEDIA_JOB_EVENT, type MediaJob } from "./async-job";

function running(job: MediaJob): boolean {
  return job.status === "queued" || job.status === "processing";
}

/**
 * Whether a job is the Studio's own to show. Workflow runs, assistant turns,
 * retouch sessions and bible portraits queue through the same rows and file
 * their results themselves; the Studio panels show only what was queued by
 * hand.
 */
export function isStudioOwned(job: Pick<MediaJob, "source">): boolean {
  return !job.source || job.source === "studio";
}

/** Every row currently queued or processing, newest first. */
export function useRunningMediaJobs(): MediaJob[] {
  const [jobs, setJobs] = useState<Map<string, MediaJob>>(() => new Map());

  useEffect(() => {
    let disposed = false;
    const ingest = (job: MediaJob) => {
      setJobs((current) => {
        const has = current.has(job.id);
        if (running(job) ? has && current.get(job.id)?.status === job.status : !has) {
          return current;
        }
        const next = new Map(current);
        if (running(job)) next.set(job.id, job);
        else next.delete(job.id);
        return next;
      });
    };
    // Without a native bridge (a browser preview, a test) `listen` rejects
    // at once; caught here rather than at unmount, so no rejection is left
    // unhandled meanwhile. The snapshot below fails quietly the same way, and
    // the hook simply reports nothing in flight.
    const unlisten = listen<MediaJob>(MEDIA_JOB_EVENT, (event) => ingest(event.payload)).catch(
      () => () => undefined,
    );
    const snapshot = () => {
      invoke<MediaJob[]>("media_job_list")
        .then((rows) => {
          if (disposed) return;
          setJobs(new Map((rows ?? []).filter(running).map((job) => [job.id, job])));
        })
        .catch(() => {
          // No command surface (browser preview, early boot): the event
          // stream still carries anything started from now on.
        });
    };
    const onVisible = () => {
      if (document.visibilityState === "visible") snapshot();
    };
    snapshot();
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      disposed = true;
      document.removeEventListener("visibilitychange", onVisible);
      void unlisten.then((stop) => stop()).catch(() => undefined);
    };
  }, []);

  return [...jobs.values()].sort((a, b) => b.createdAt.localeCompare(a.createdAt));
}

// A synchronous render writes no job row: its only trace is the promise of
// the surface that asked for it. That promise outlives the surface (the home
// or the image desk can be left mid-render and the picture still lands), so
// its count lives here, beside the rows, and not in the surface's state,
// which went back to zero the moment the surface was left.
let rendersInFlight = 0;
/** The same count, for the renders asked from a project's creation space,
 * keyed by the space (its project may not be made yet, and gets its id
 * mid-render): its media shows them as tiles that are still rendering. */
const inFlightByProject = new Map<string, number>();
const inFlightListeners = new Set<() => void>();

function announceInFlight() {
  for (const listener of inFlightListeners) listener();
}

/** Count `count` renders until the returned release is called, once. A
 * render asked from a creation space names the space. */
export function beginRenders(count = 1, project?: string): () => void {
  rendersInFlight += count;
  if (project !== undefined) {
    inFlightByProject.set(project, (inFlightByProject.get(project) ?? 0) + count);
  }
  announceInFlight();
  let released = false;
  return () => {
    if (released) return;
    released = true;
    rendersInFlight -= count;
    if (project !== undefined) {
      const left = (inFlightByProject.get(project) ?? 0) - count;
      if (left > 0) inFlightByProject.set(project, left);
      else inFlightByProject.delete(project);
    }
    announceInFlight();
  };
}

function subscribeInFlight(listener: () => void): () => void {
  inFlightListeners.add(listener);
  return () => {
    inFlightListeners.delete(listener);
  };
}

/** The synchronous renders a creation space's media is waiting for. */
export function useCreationRendersInFlight(project: string): number {
  return useSyncExternalStore(
    subscribeInFlight,
    () => inFlightByProject.get(project) ?? 0,
    () => 0,
  );
}

/** The synchronous renders still on their way, whichever surface asked. */
export function useRendersInFlight(): number {
  return useSyncExternalStore(
    subscribeInFlight,
    () => rendersInFlight,
    () => 0,
  );
}
