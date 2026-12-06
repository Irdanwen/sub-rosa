// The project a creation space makes for (ADR-0170), shared by the desktop's
// creation space and the phone's project screen: the project named by the
// place, read once; "Untitled project" made by the first render that needs
// it, once, never by opening the space; every file made here filed into it;
// and what is still rendering for it, queued or synchronous.
//
// The screens differ in how they say where they are; this hook only tells
// them, through `onProject`, that the project was found gone (`undefined`)
// or was just made (its id).

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import { type CreationPlace, STUDIO_MEDIA_CHANGED_EVENT } from "../../../lib/studio/creation-place";
import type { MediaJob } from "../../../lib/studio/async-job";
import {
  useCreationRendersInFlight,
  useRunningMediaJobs,
} from "../../../lib/studio/media-jobs-live";
import {
  getProject,
  LAST_PROJECT_KEY,
  newProject,
  type ProjectDocument,
  saveProject,
} from "../../../lib/studio/projects";
import { fileIntoProject } from "../home/home-request";
import type { CreateMode } from "../studio-place";

export interface CreationProject {
  id: string;
  name: string;
  document?: ProjectDocument;
}

/** What a project's synchronous renders are counted under: one name for as
 * long as the project exists, so a screen that opens later (the phone's
 * media, pushed over the space) still sees what is on its way, and a space
 * that moves to another project counts that project's renders, not the
 * first one's. */
export function projectRenderKey(projectId: string): string {
  return `project:${projectId}`;
}

/** What is still rendering for a project: the rows queued for it, and the
 * synchronous renders asked under its key, plus those an untitled space
 * asked before its project was made (`untitledKey`). */
export function useProjectRenders(
  projectId: string | undefined,
  key: string,
  untitledKey?: string,
): { queued: MediaJob[]; synchronous: number } {
  const rows = useRunningMediaJobs();
  const queued = rows.filter((row) => Boolean(row.projectId) && row.projectId === projectId);
  const own = useCreationRendersInFlight(key);
  const before = useCreationRendersInFlight(untitledKey ?? key);
  const synchronous = own + (untitledKey && untitledKey !== key ? before : 0);
  // A queued render that lands leaves the list: the media reloads to show it.
  const queuedIds = queued.map((row) => row.id).join(",");
  const previous = useRef(queuedIds);
  useEffect(() => {
    if (previous.current !== queuedIds) {
      previous.current = queuedIds;
      window.dispatchEvent(new Event(STUDIO_MEDIA_CHANGED_EVENT));
    }
  }, [queuedIds]);
  return { queued, synchronous };
}

export function useProjectCreation({
  projectId,
  mode,
  onProject,
  layout = "panel",
}: {
  /** The project the place names; none for an untitled space. */
  projectId?: string;
  mode: CreateMode;
  /** The named project is gone (`undefined`), or one was just made (its id).
   * Not called once the space has been left. */
  onProject: (projectId: string | undefined, mode: CreateMode) => void;
  /** How the screens draw themselves in this space (CreationPlace.layout). */
  layout?: "panel" | "dock";
}) {
  const [project, setProject] = useState<CreationProject>();
  const [notice, setNotice] = useState("");

  // A render that finishes after the space was left still files into its
  // project, but does not pull the person back to it.
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const tell = useCallback(
    (id: string | undefined, nextMode: CreateMode) => {
      if (mounted.current) onProject(id, nextMode);
    },
    [onProject],
  );

  // The project named by the place, while it exists and is not archived;
  // otherwise the space is an untitled one, and says so in its place. A
  // render waits for this reading: it never files into a new project while
  // the place names one.
  const loading = useRef<Promise<"found" | "gone" | "failed"> | undefined>(undefined);
  useEffect(() => {
    if (!projectId) {
      loading.current = undefined;
      setProject(undefined);
      return;
    }
    if (project?.id === projectId) return;
    let cancelled = false;
    const reading = getProject(projectId);
    loading.current = reading.then(
      (found) => (found && !found.archived ? "found" : "gone"),
      () => "failed" as const,
    );
    reading
      .then((found) => {
        if (cancelled) return;
        if (!found || found.archived) {
          setProject(undefined);
          tell(undefined, mode);
          return;
        }
        setProject({ id: found.id, name: found.name, document: found.document });
        try {
          window.localStorage.setItem(LAST_PROJECT_KEY, found.id);
        } catch {
          // Remembering the project is a nicety.
        }
      })
      .catch((cause) => {
        if (!cancelled) setNotice(messageFromError(cause));
      });
    return () => {
      cancelled = true;
    };
  }, [projectId, project?.id, mode, tell]);

  // The project, made on demand and once: concurrent renders share the one
  // promise, and a failure is forgotten so the next render tries again.
  const current = useRef<{ id: string; name: string } | undefined>(undefined);
  current.current = project && project.id === projectId ? project : undefined;
  const named = useRef(projectId);
  named.current = projectId;
  const making = useRef<Promise<{ id: string; name: string }> | undefined>(undefined);
  const modeRef = useRef(mode);
  modeRef.current = mode;
  const resolve = useCallback(async () => {
    if (current.current) return current.current;
    if (named.current) {
      // The place names a project still being read: wait for it, and never
      // replace it with a new one because it was slow or could not be read.
      const id = named.current;
      const outcome = await loading.current;
      // Read again: the reading may have set it while this waited.
      const loaded = (): { id: string; name: string } | undefined => current.current;
      if (outcome === "found") return { id, name: loaded()?.name ?? "" };
      if (outcome !== "gone") throw new Error(t("The project could not be opened."));
    }
    making.current ??= (async () => {
      const saved = await saveProject(newProject(t("Untitled project")), null);
      const made = { id: saved.id, name: saved.name };
      // Remembered at once, not only when a file is filed into it: a render
      // that goes through the queue files natively, and the next tile must
      // open this project rather than make a second untitled one.
      try {
        window.localStorage.setItem(LAST_PROJECT_KEY, saved.id);
      } catch {
        // Remembering the project is a nicety.
      }
      current.current = made;
      setProject({ ...made, document: saved.document });
      tell(saved.id, modeRef.current);
      return made;
    })();
    try {
      return await making.current;
    } catch (cause) {
      making.current = undefined;
      throw cause;
    }
  }, [tell]);

  const [untitledKey] = useState(() => `untitled:${crypto.randomUUID()}`);
  const counted = project?.id ?? projectId;
  const key = counted ? projectRenderKey(counted) : untitledKey;
  const place = useMemo<CreationPlace>(
    () => ({
      key,
      layout,
      project: async () => {
        try {
          return (await resolve()).id;
        } catch (cause) {
          setNotice(
            t("The project could not be made: {reason}", { reason: messageFromError(cause) }),
          );
          return undefined;
        }
      },
      file: async (artifactId) => {
        try {
          await fileIntoProject(artifactId, await resolve());
          setNotice("");
        } catch {
          setNotice(t("Saved in the gallery. It could not be added to the project."));
        }
        window.dispatchEvent(new Event(STUDIO_MEDIA_CHANGED_EVENT));
      },
    }),
    [key, resolve, layout],
  );

  // What is still rendering for this project: queued renders by their row,
  // synchronous ones by the space that asked.
  const renders = useProjectRenders(project?.id, key, untitledKey);

  return { project, notice, setNotice, place, ...renders };
}
