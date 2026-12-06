// The black viewer of the Studio's phone screens, and what it hands on: a
// clip continued becomes the first frame of a new shot in the video panel of
// its project, a prompt reused fills the image panel of its project. Each
// screen mounts its own viewer over its own list; the hand-off itself waits
// in memory for the panel the next screen draws.

import { type ReactNode, useCallback, useState } from "react";
import { artifactDataUrl, evictArtifactDataUrl } from "../../../../lib/artifact-media";
import { hapticNotify } from "../../../../lib/haptics";
import { deleteArtifact } from "../../../../lib/studio/artifacts";
import { continuationPrompt, extractHandoffFrame } from "../../../../lib/studio/frames";
import { handOffImagePrompt } from "../../../../lib/studio/prompt-handoff";
import type { StudioArtifact } from "../../../../lib/studio/types";
import type { VideoHandoff } from "./StudioVideoPanel";
import { StudioViewer } from "./StudioViewer";

let pendingVideo: VideoHandoff | undefined;

/** Leaves a clip's last frame for the next video panel to open with. */
export function leaveVideoHandoff(handoff: VideoHandoff): void {
  pendingVideo = handoff;
}

/** The frame left for the video panel, once: reading it clears it. */
export function takeVideoHandoff(): VideoHandoff | undefined {
  const handoff = pendingVideo;
  pendingVideo = undefined;
  return handoff;
}

export function useStudioViewer({
  refresh,
  canRemoveBackground,
  toProject,
}: {
  /** Reads the gallery again after a deletion or an upscale. */
  refresh: () => void;
  canRemoveBackground: boolean;
  /** Opens the creation screen of the project a file belongs to, in a mode. */
  toProject: (mode: "image" | "video", artifact: StudioArtifact) => void;
}): {
  open: (artifact: StudioArtifact, among: StudioArtifact[]) => void;
  continueShot: (artifact: StudioArtifact) => void;
  reusePrompt: (artifact: StudioArtifact) => void;
  /** Bumped when a mark changed in the viewer, so a grid behind rereads. */
  libraryVersion: number;
  viewer: ReactNode;
} {
  const [preview, setPreview] = useState<StudioArtifact | null>(null);
  const [among, setAmong] = useState<StudioArtifact[]>([]);
  const [libraryVersion, setLibraryVersion] = useState(0);

  const open = useCallback((artifact: StudioArtifact, list: StudioArtifact[]) => {
    setPreview(artifact);
    setAmong(list);
  }, []);

  const continueShot = useCallback(
    async (artifact: StudioArtifact) => {
      try {
        // Videos resolve to a blob: URL on the phone, which is what a <video>
        // needs to seek at all (a data: URL cannot answer a byte-range request).
        const frame = await extractHandoffFrame(await artifactDataUrl(artifact));
        leaveVideoHandoff({
          dataUrl: frame.dataUrl,
          prompt: continuationPrompt(artifact.prompt ?? ""),
          artifactId: artifact.id,
          model: artifact.model,
          fileName: artifact.fileName,
          timeSeconds: frame.timeSeconds,
          durationSeconds: frame.durationSeconds,
        });
        setPreview(null);
        toProject("video", artifact);
        hapticNotify("success");
      } catch {
        hapticNotify("error");
      }
    },
    [toProject],
  );

  const reusePrompt = useCallback(
    (artifact: StudioArtifact) => {
      handOffImagePrompt(artifact.prompt);
      setPreview(null);
      toProject("image", artifact);
    },
    [toProject],
  );

  const viewer = preview ? (
    <StudioViewer
      artifact={preview}
      among={among.length ? among : [preview]}
      onNavigate={setPreview}
      onClose={() => setPreview(null)}
      onDelete={() => {
        // Deleting moves on to the neighbour, as a photo viewer does, so the
        // viewer is never torn down and rebuilt around the deletion.
        const list = among.length ? among : [preview];
        const at = list.findIndex((entry) => entry.path === preview.path);
        const neighbour = list[at + 1] ?? list[at - 1] ?? null;
        setAmong(list.filter((entry) => entry.path !== preview.path));
        setPreview(neighbour);
        void deleteArtifact(preview)
          .then(() => {
            evictArtifactDataUrl(preview.path);
            refresh();
            setLibraryVersion((version) => version + 1);
          })
          .catch(() => {
            // Removal failures leave the tile in place; the next read retries.
          });
      }}
      onMarked={() => setLibraryVersion((version) => version + 1)}
      onContinueShot={preview.kind === "video" ? () => void continueShot(preview) : undefined}
      onReusePrompt={() => reusePrompt(preview)}
      onUpscaled={refresh}
      canRemoveBackground={canRemoveBackground}
    />
  ) : null;

  return {
    open,
    continueShot: (artifact) => void continueShot(artifact),
    reusePrompt,
    libraryVersion,
    viewer,
  };
}
