// A model watches the montage and says what is weak.
//
// The feedback loop a pipeline plateaus without: otherwise the only critic is
// the person, on the sixth shot, after paying for all six. One frame per
// picture clip rather than the film: a contact sheet is what a supervisor
// looks at, it costs a fraction of a video call, and the picture is what
// drifts. Best-effort like every judge (lib/studio/judge.ts): a refusal or an
// unreadable answer is "no opinion", never an error. It spends: it runs only
// when the person asks.

import { t } from "../../i18n";
import { artifactSrc, readArtifactBase64 } from "../artifacts";
import { modelsOfType } from "../catalog";
import { extractFrameAt } from "../frames";
import { type JudgeSubject, type JudgeVerdict, judge, pickJudgeModel } from "../judge";
import type { MediaCatalog, StudioArtifact } from "../types";
import { type EditorDocument, fps, sourceFrame } from "./document";

/** The picture clips a viewer sees, in the order they are seen. */
function pictureClips(doc: EditorDocument) {
  const visible = new Set(
    doc.tracks.filter((track) => track.kind === "video" && !track.hidden).map((track) => track.id),
  );
  return doc.clips
    .filter((clip) => visible.has(clip.trackId) && clip.artifactId)
    .sort((a, b) => a.start - b.start);
}

/** A still's media type, from its file name. */
function stillType(fileName: string): string {
  const extension = fileName.split(".").pop()?.toLowerCase();
  return extension === "jpg" || extension === "jpeg"
    ? "image/jpeg"
    : extension === "webp"
      ? "image/webp"
      : "image/png";
}

/** The judge this account can use, or why there is none. */
export function montageJudge(catalog: MediaCatalog | undefined): string | undefined {
  return catalog ? pickJudgeModel(modelsOfType(catalog, "text")) : undefined;
}

export async function reviewMontage(
  doc: EditorDocument,
  artifacts: readonly StudioArtifact[],
  model: string,
  brief?: string,
): Promise<JudgeVerdict | undefined> {
  const byId = new Map(artifacts.map((artifact) => [artifact.id, artifact]));
  const rate = fps(doc);
  const subjects: JudgeSubject[] = [];
  for (const [index, clip] of pictureClips(doc).entries()) {
    const artifact = byId.get(clip.artifactId ?? "");
    if (!artifact) continue;
    try {
      const imageDataUri =
        artifact.kind === "image"
          ? `data:${stillType(artifact.fileName)};base64,${await readArtifactBase64(artifact)}`
          : (
              await extractFrameAt(
                artifactSrc(artifact),
                sourceFrame(clip, clip.duration / 2) / rate,
              )
            ).dataUrl;
      subjects.push({
        label: t("Shot {number}", { number: index + 1 }),
        intent: artifact.prompt || undefined,
        imageDataUri,
      });
    } catch {
      // A shot whose frame will not decode is left out rather than stopping
      // the review of the ones that will.
    }
  }
  return judge(
    {
      subjects,
      brief: brief?.trim() || undefined,
      lens: "the cut as a whole: continuity, rhythm, and whether any shot lets the others down",
    },
    model,
  );
}
