// What the Studio's timeline does to a montage document beyond editing one
// clip: its picture format and frame rate, and placing media in it (a file
// dropped on a track, a chain of shots, a film an app produced). Pure, so the
// rules are tested without a canvas; the components only measure and commit.

import { t } from "../../i18n";
import { FRAME_RATES, type FrameRate, framesPerSecond } from "../timeline/timebase";
import type { AudioLane } from "../timeline/types";
import type { ArtifactKind, StudioArtifact } from "../types";
import {
  createEditorClip,
  type EditorClip,
  type EditorDocument,
  type EditorTrack,
  fps,
  insertionTrack,
  sourceFrame,
} from "./document";

/** What a file from the project's media carries when it is dragged onto a
 * track: its artifact id. */
export const MONTAGE_ARTIFACT_MIME = "application/x-subrosa-artifact";

/** Picture shapes the inspector offers, as width over height. */
export const MONTAGE_ASPECTS = {
  "16:9": [16, 9],
  "9:16": [9, 16],
  "1:1": [1, 1],
  "4:5": [4, 5],
  "21:9": [21, 9],
} as const satisfies Record<string, readonly [number, number]>;
export type MontageAspect = keyof typeof MONTAGE_ASPECTS;

/** Resolutions, named by the picture's short side. */
export const MONTAGE_RESOLUTIONS = { "720p": 720, "1080p": 1080, "4K": 2160 } as const;
export type MontageResolution = keyof typeof MONTAGE_RESOLUTIONS;

const even = (value: number) => Math.max(2, Math.round(value / 2) * 2);

/** The frame size of an aspect at a resolution. Sides are even: encoders
 * refuse odd ones. */
export function montageSize(
  aspect: MontageAspect,
  resolution: MontageResolution,
): { width: number; height: number } {
  const [w, h] = MONTAGE_ASPECTS[aspect];
  const short = MONTAGE_RESOLUTIONS[resolution];
  return w >= h
    ? { width: even((short * w) / h), height: short }
    : { width: short, height: even((short * h) / w) };
}

/** Which aspect and resolution a document is, when it is one of the offered
 * ones; a size made elsewhere reads as custom rather than being rounded. */
export function montageFormat(doc: Pick<EditorDocument, "width" | "height">): {
  aspect?: MontageAspect;
  resolution?: MontageResolution;
} {
  for (const aspect of Object.keys(MONTAGE_ASPECTS) as MontageAspect[]) {
    for (const resolution of Object.keys(MONTAGE_RESOLUTIONS) as MontageResolution[]) {
      const size = montageSize(aspect, resolution);
      if (size.width === doc.width && size.height === doc.height) return { aspect, resolution };
    }
  }
  return {};
}

/** The key of FRAME_RATES a document runs at, when it is one of them. */
export function frameRateKey(rate: FrameRate): string | undefined {
  return Object.entries(FRAME_RATES).find(
    ([, candidate]) => candidate.base === rate.base && candidate.ntsc === rate.ntsc,
  )?.[0];
}

/**
 * The same montage at another frame rate.
 *
 * Every position in the document is a whole frame, so a new rate rescales
 * all of them: the cut keeps its timing in seconds instead of playing faster
 * or slower. Each clip's start and end are rescaled, so clips that touched
 * still touch. A clip that rounding would push past the end of its source is
 * shortened by the frame it gained.
 */
export function retimeMontage(doc: EditorDocument, rate: FrameRate): EditorDocument {
  const factor = framesPerSecond(rate) / fps(doc);
  if (factor === 1) return { ...doc, frameRate: { ...rate } };
  const scale = (frame: number) => Math.round(frame * factor);
  const clips = doc.clips.map((clip): EditorClip => {
    const properties = Object.fromEntries(
      Object.entries(clip.properties).map(([key, points]) => [
        key,
        points.map((point) => ({ ...point, frame: scale(point.frame) })),
      ]),
    ) as EditorClip["properties"];
    // Ends are scaled, not lengths: two clips that touched still touch, with
    // no black frame and no overlap between them.
    const start = scale(clip.start);
    const next: EditorClip = {
      ...clip,
      start,
      duration: Math.max(1, scale(clip.start + clip.duration) - start),
      sourceStart: scale(clip.sourceStart),
      sourceDuration: Math.max(1, Math.floor(clip.sourceDuration * factor)),
      fadeIn: scale(clip.fadeIn),
      fadeOut: scale(clip.fadeOut),
      ...(clip.fadeInOffset !== undefined ? { fadeInOffset: scale(clip.fadeInOffset) } : {}),
      ...(clip.fadeOutOffset !== undefined ? { fadeOutOffset: scale(clip.fadeOutOffset) } : {}),
      properties,
    };
    if (next.artifactId)
      while (next.duration > 1 && sourceFrame(next, next.duration) > next.sourceDuration + 0.01)
        next.duration -= 1;
    next.fadeIn = Math.min(next.fadeIn, next.duration);
    next.fadeOut = Math.min(next.fadeOut, next.duration);
    return next;
  });
  return { ...doc, frameRate: { ...rate }, clips };
}

const PICTURE_KINDS: readonly ArtifactKind[] = ["video", "image"];

/** Whether a file of this kind may sit on this track. */
export function fitsTrack(kind: ArtifactKind, track: EditorTrack): boolean {
  return PICTURE_KINDS.includes(kind) ? track.kind === "video" : track.kind === "audio";
}

/** The first free frame at the end of a track. */
export function trackEnd(doc: EditorDocument, trackId: string): number {
  return Math.max(
    0,
    ...doc.clips.filter((clip) => clip.trackId === trackId).map((c) => c.start + c.duration),
  );
}

/**
 * A file placed in the montage: on the track it was dropped on when it
 * belongs there, otherwise on the track of its kind; at the frame it was
 * dropped on, otherwise after the last clip of that track. A still lasts
 * five seconds and can be stretched to a day.
 */
export function placeMedia(
  doc: EditorDocument,
  artifact: Pick<StudioArtifact, "id" | "kind" | "prompt" | "fileName">,
  seconds: number,
  at: { trackId?: string; frame?: number } = {},
): { doc: EditorDocument; clip: EditorClip } {
  const dropped = doc.tracks.find((track) => track.id === at.trackId);
  const track =
    dropped && !dropped.locked && !dropped.hidden && fitsTrack(artifact.kind, dropped)
      ? dropped
      : insertionTrack(doc, artifact.kind);
  if (!track) throw new Error(t("Unlock a matching track before adding media."));
  const rate = fps(doc);
  const clip = createEditorClip({
    trackId: track.id,
    name: artifact.prompt?.slice(0, 60) || artifact.fileName,
    artifactId: artifact.id,
    duration: Math.max(1, Math.floor(seconds * rate)),
    sourceDuration: Math.max(1, Math.floor((artifact.kind === "image" ? 86400 : seconds) * rate)),
    start:
      track === dropped && at.frame !== undefined
        ? Math.max(0, Math.round(at.frame))
        : trackEnd(doc, track.id),
  });
  return { doc: { ...doc, clips: [...doc.clips, clip] }, clip };
}

/** The track a sound lane of an older cut list lands on. */
const LANE_TRACK: Record<AudioLane, string> = {
  dialogue: "dialogue",
  sfx: "effects",
  music: "music",
};

/**
 * A film an app produced, laid at the end of the picture track: its shots in
 * order, each cut where its successor took over, and its sounds on their
 * lanes at the moment they were heard. Files that are gone are left out and
 * counted, so a partial film still opens.
 */
export function placeProduction(
  doc: EditorDocument,
  cut: {
    name: string;
    shots: ReadonlyArray<{ artifactId: string; parentHandoffSeconds?: number }>;
    sounds: ReadonlyArray<{ artifactId: string; lane: AudioLane; atSeconds: number }>;
  },
  files: ReadonlyMap<string, { artifact: StudioArtifact; seconds: number }>,
): { doc: EditorDocument; placed: number; missing: number } {
  const picture = doc.tracks.find((track) => track.id === "picture");
  if (!picture || picture.locked || picture.hidden)
    throw new Error(t("Unlock and show the picture track before appending takes."));
  const rate = fps(doc);
  const origin = trackEnd(doc, picture.id);
  let start = origin;
  const clips: EditorClip[] = [];
  let missing = 0;
  for (const [index, shot] of cut.shots.entries()) {
    const file = files.get(shot.artifactId);
    if (!file?.seconds) {
      missing += 1;
      continue;
    }
    const handoff = shot.parentHandoffSeconds;
    const out =
      typeof handoff === "number" && handoff > 0 ? Math.min(file.seconds, handoff) : file.seconds;
    const sourceDuration = Math.max(1, Math.floor(file.seconds * rate));
    const duration = Math.max(1, Math.min(sourceDuration, Math.round(out * rate)));
    clips.push(
      createEditorClip({
        trackId: picture.id,
        name: file.artifact.prompt?.slice(0, 60) || t("Shot {number}", { number: index + 1 }),
        artifactId: file.artifact.id,
        start,
        duration,
        sourceDuration,
      }),
    );
    start += duration;
  }
  for (const sound of cut.sounds) {
    const file = files.get(sound.artifactId);
    const track = doc.tracks.find(
      (candidate) => candidate.id === LANE_TRACK[sound.lane] && candidate.kind === "audio",
    );
    if (!file?.seconds || !track || track.locked || track.hidden) {
      if (!file?.seconds) missing += 1;
      continue;
    }
    const sourceDuration = Math.max(1, Math.floor(file.seconds * rate));
    clips.push(
      createEditorClip({
        trackId: track.id,
        name: file.artifact.prompt?.slice(0, 60) || file.artifact.fileName,
        artifactId: file.artifact.id,
        start: origin + Math.max(0, Math.round(sound.atSeconds * rate)),
        duration: sourceDuration,
        sourceDuration,
      }),
    );
  }
  return { doc: { ...doc, clips: [...doc.clips, ...clips] }, placed: clips.length, missing };
}
