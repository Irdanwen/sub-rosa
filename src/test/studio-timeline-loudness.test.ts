/**
 * An exported film plays at one steady programme loudness (ADR-0033), now
 * that the timeline exports what Assemble used to: the montage is measured
 * through the offline mix, to BS.1770, and the export's output takes the one
 * gain that brings it to -14 LUFS without letting a peak clip.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";
import { createEditorClip, createEditorDocument } from "../lib/studio/editor/document";
import { DEFAULT_TARGET_LUFS, applyGain, integratedLufs } from "../lib/studio/loudness";

const mix = vi.hoisted(() => ({ render: vi.fn() }));
vi.mock("../lib/studio/mix", async (original) => ({
  ...(await original<typeof import("../lib/studio/mix")>()),
  renderMix: mix.render,
}));

import { levelGain, montageLevel, montageMix } from "../lib/studio/editor/level";

const RATE = 48000;

/** A stereo 1 kHz tone, at an amplitude, for some seconds. */
function tone(amplitude: number, seconds = 6, peakAt?: number): Float32Array[] {
  const left = new Float32Array(RATE * seconds);
  for (let index = 0; index < left.length; index += 1)
    left[index] = amplitude * Math.sin((2 * Math.PI * 1000 * index) / RATE);
  if (peakAt !== undefined) left[Math.round(peakAt * RATE)] = 0.9;
  return [left, Float32Array.from(left)];
}

/** What the export's output carries: the programme times the level gain. */
function exported(channels: Float32Array[]): Float32Array[] {
  const copy = channels.map((channel) => Float32Array.from(channel));
  applyGain(copy, levelGain(channels, RATE));
  return copy;
}

const lufs = (channels: Float32Array[]) => integratedLufs({ sampleRate: RATE, channels });

describe("the exported film's level", () => {
  it("brings a quiet film up to -14 LUFS, within half a unit", () => {
    const quiet = tone(0.02);
    expect(lufs(quiet)).toBeLessThan(-30);
    expect(lufs(exported(quiet))).toBeCloseTo(DEFAULT_TARGET_LUFS, 0);
    expect(Math.abs(lufs(exported(quiet)) - DEFAULT_TARGET_LUFS)).toBeLessThan(0.5);
  });

  it("brings a loud film down to -14 LUFS, within half a unit", () => {
    const loud = tone(0.8);
    expect(lufs(loud)).toBeGreaterThan(-6);
    expect(Math.abs(lufs(exported(loud)) - DEFAULT_TARGET_LUFS)).toBeLessThan(0.5);
  });

  it("stops raising a quiet film where its loudest peak would clip", () => {
    const peaky = tone(0.02, 6, 3);
    const out = exported(peaky);
    let peak = 0;
    for (const channel of out)
      for (const sample of channel) peak = Math.max(peak, Math.abs(sample));
    // Raised until the peak touches full scale, and no further: short of the
    // target rather than distorted.
    expect(peak).toBeCloseTo(1, 5);
    expect(lufs(out)).toBeGreaterThan(lufs(peaky));
    expect(lufs(out)).toBeLessThan(DEFAULT_TARGET_LUFS - 1);
  });
});

describe("the montage as the offline mix measures it", () => {
  const artifacts = [
    { id: "shot.mp4", kind: "video" as const },
    { id: "line.mp3", kind: "speech" as const },
    { id: "score.mp3", kind: "music" as const },
    { id: "still.png", kind: "image" as const },
  ];

  function montage() {
    const doc = createEditorDocument();
    const line = createEditorClip({
      trackId: "dialogue",
      name: "line",
      artifactId: "line.mp3",
      start: 30,
      duration: 60,
      sourceStart: 15,
    });
    line.properties.volume = [{ frame: 0, value: 0.8 }];
    doc.clips.push(
      createEditorClip({ trackId: "picture", name: "shot", artifactId: "shot.mp4", duration: 90 }),
      createEditorClip({
        trackId: "picture",
        name: "still",
        artifactId: "still.png",
        start: 90,
        duration: 30,
      }),
      line,
      createEditorClip({ trackId: "music", name: "score", artifactId: "score.mp3", duration: 120 }),
    );
    return doc;
  }

  it("hears every audible clip on its lane, at its place and its level", () => {
    const input = montageMix(montage(), artifacts);
    expect(input.durationSeconds).toBe(4);
    expect(input.sources).toEqual([
      { id: "shot.mp4", lane: "clips", atSeconds: 0, inSeconds: 0, outSeconds: 3, gain: 1 },
      {
        id: "line.mp3",
        lane: "dialogue",
        atSeconds: 1,
        inSeconds: 0.5,
        outSeconds: 2.5,
        gain: 0.8,
      },
      { id: "score.mp3", lane: "music", atSeconds: 0, inSeconds: 0, outSeconds: 4, gain: 1 },
    ]);
  });

  it("leaves out what is not heard", () => {
    const doc = montage();
    doc.tracks = doc.tracks.map((track) =>
      track.id === "music" ? { ...track, muted: true } : track,
    );
    expect(montageMix(doc, artifacts).sources.map((source) => source.id)).toEqual([
      "shot.mp4",
      "line.mp3",
    ]);
  });

  beforeEach(() => mix.render.mockReset());

  it("asks the offline mix for the unlevelled programme, and levels it from there", async () => {
    const channels = tone(0.02);
    mix.render.mockResolvedValue({
      buffer: {
        numberOfChannels: 2,
        sampleRate: RATE,
        getChannelData: (index: number) => channels[index],
      },
      measuredLufs: lufs(channels),
      appliedGain: 1,
    });
    const buffers = new Map<string, AudioBuffer>();
    const level = await montageLevel(montage(), artifacts, buffers);
    const [plan, options] = mix.render.mock.calls[0];
    expect(plan.sources).toHaveLength(3);
    // The music dips under the line, as on the monitor.
    expect(plan.automation.music?.length).toBeGreaterThan(0);
    expect(options).toEqual({ buffers, targetLufs: null });
    expect(level?.measuredLufs).toBeLessThan(-30);
    const out = channels.map((channel) => Float32Array.from(channel));
    applyGain(out, level?.gain ?? 1);
    expect(Math.abs(lufs(out) - DEFAULT_TARGET_LUFS)).toBeLessThan(0.5);
  });

  it("keeps the levels of a silent cut, or where there is no offline audio", async () => {
    mix.render.mockResolvedValue(undefined);
    expect(await montageLevel(montage(), artifacts, new Map())).toBeUndefined();
  });
});
