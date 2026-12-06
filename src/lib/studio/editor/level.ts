// The exported film's level (ADR-0033's promise, kept by the timeline): one
// steady programme loudness, to BS.1770, whatever the clips were made at.
//
// Nothing here measures or mixes on its own. The montage is described to the
// offline mix (`../mix`: `planMix`, `renderMix`) with the buffers the export
// already decoded, the programme is measured by `../loudness`, and the one
// gain it asks for is what the export's output stage applies. The live graph
// the recorder captures keeps its own automation (speed ramps, keyframed
// levels); the measurement reads each clip at its base level and speed, which
// is what a programme's integrated loudness depends on.

import { DEFAULT_TARGET_LUFS, integratedLufs, normalizationGain } from "../loudness";
import { type MixInput, type MixLane, type MixSource, planMix, renderMix } from "../mix";
import type { StudioArtifact } from "../types";
import { durationFrames, type EditorDocument, fps, valueAt } from "./document";
import { ducksUnderDialogue } from "./duck";

/** The montage as the offline mix sees it: every audible clip, on its lane. */
export function montageMix(
  doc: EditorDocument,
  artifacts: readonly Pick<StudioArtifact, "id" | "kind">[],
): MixInput {
  const rate = fps(doc);
  const audible = new Set(
    artifacts.filter((artifact) => artifact.kind !== "image").map((artifact) => artifact.id),
  );
  const sources: MixSource[] = [];
  for (const clip of doc.clips) {
    const track = doc.tracks.find((candidate) => candidate.id === clip.trackId);
    if (!track || track.muted || track.hidden || !clip.artifactId) continue;
    if (!audible.has(clip.artifactId)) continue;
    const lane: MixLane =
      track.kind === "video"
        ? "clips"
        : track.id === "dialogue"
          ? "dialogue"
          : ducksUnderDialogue(track)
            ? "music"
            : "sfx";
    sources.push({
      id: clip.artifactId,
      lane,
      atSeconds: clip.start / rate,
      inSeconds: clip.sourceStart / rate,
      outSeconds: (clip.sourceStart + clip.duration) / rate,
      gain: valueAt(clip.properties.volume, 0, 1),
    });
  }
  return { durationSeconds: durationFrames(doc) / rate, sources };
}

/**
 * The gain that brings a programme to the target, held under full scale: a
 * quiet film with one loud peak is raised until that peak touches 0 dBFS and
 * no further, rather than clipped (which is what clamping samples would do).
 */
export function levelGain(
  channels: readonly Float32Array[],
  sampleRate: number,
  targetLufs: number = DEFAULT_TARGET_LUFS,
  /** The programme's integrated loudness, when it was already measured. */
  measuredLufs: number = integratedLufs({ sampleRate, channels }),
): number {
  const gain = normalizationGain(measuredLufs, targetLufs);
  let peak = 0;
  for (const channel of channels)
    for (let index = 0; index < channel.length; index += 1)
      peak = Math.max(peak, Math.abs(channel[index]));
  return peak > 0 ? Math.min(gain, 1 / peak) : gain;
}

/**
 * Measure the montage through the offline mix and say which gain its export
 * needs. `undefined` when there is nothing to measure (a silent cut, or no
 * offline audio on this device): the export then keeps its levels.
 */
export async function montageLevel(
  doc: EditorDocument,
  artifacts: readonly Pick<StudioArtifact, "id" | "kind">[],
  buffers: ReadonlyMap<string, AudioBuffer>,
): Promise<{ measuredLufs: number; gain: number } | undefined> {
  const rendered = await renderMix(planMix(montageMix(doc, artifacts)), {
    buffers,
    targetLufs: null,
  });
  if (!rendered || !Number.isFinite(rendered.measuredLufs)) return undefined;
  const channels = Array.from({ length: rendered.buffer.numberOfChannels }, (_, index) =>
    rendered.buffer.getChannelData(index),
  );
  return {
    measuredLufs: rendered.measuredLufs,
    gain: levelGain(
      channels,
      rendered.buffer.sampleRate,
      DEFAULT_TARGET_LUFS,
      rendered.measuredLufs,
    ),
  };
}
