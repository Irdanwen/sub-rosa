// What the Studio's phone screens show, read where each screen stands: every
// file of the gallery, read again whenever something lands. A file lands by a
// synchronous render filed here (the media-changed event), by an image job
// recovered at launch, or by a queued render that leaves the running rows,
// whichever screen queued it. Only the screen on top is mounted, so each one
// reads for itself.

import { useCallback, useEffect, useRef, useState } from "react";
import { listArtifacts } from "../../../../lib/studio/artifacts";
import { STUDIO_MEDIA_CHANGED_EVENT } from "../../../../lib/studio/creation-place";
import { STUDIO_IMAGE_RECOVERED_EVENT } from "../../../../lib/studio/image-job-recovery";
import { useRunningMediaJobs } from "../../../../lib/studio/media-jobs-live";
import type { StudioArtifact } from "../../../../lib/studio/types";

export function useStudioArtifacts(): {
  /** `null` until the first read answers. */
  artifacts: StudioArtifact[] | null;
  refresh: () => void;
} {
  const [artifacts, setArtifacts] = useState<StudioArtifact[] | null>(null);
  const reading = useRef(0);
  const refresh = useCallback(() => {
    const read = ++reading.current;
    listArtifacts()
      .then((list) => {
        // A slower, older read never overwrites a newer one.
        if (read === reading.current) setArtifacts(list);
      })
      .catch(() => {
        if (read === reading.current) setArtifacts((current) => current ?? []);
      });
  }, []);
  useEffect(() => {
    refresh();
    window.addEventListener(STUDIO_MEDIA_CHANGED_EVENT, refresh);
    window.addEventListener(STUDIO_IMAGE_RECOVERED_EVENT, refresh);
    return () => {
      window.removeEventListener(STUDIO_MEDIA_CHANGED_EVENT, refresh);
      window.removeEventListener(STUDIO_IMAGE_RECOVERED_EVENT, refresh);
    };
  }, [refresh]);
  // A queued render that finishes leaves the running rows: its file is on
  // disk by then (Rust saves before it marks the row done).
  const running = useRunningMediaJobs()
    .map((job) => job.id)
    .join(",");
  const previous = useRef(running);
  useEffect(() => {
    if (previous.current === running) return;
    previous.current = running;
    refresh();
  }, [running, refresh]);
  return { artifacts, refresh };
}
