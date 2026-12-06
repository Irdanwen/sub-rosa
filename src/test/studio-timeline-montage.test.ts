/**
 * What the Studio's timeline does to a montage document (ADR-0170): its
 * format and frame rate, placing a file where it was dropped, a film an app
 * produced, a chain cut where each shot was taken over, and the subtitles an
 * editable export now carries (they came with Assemble).
 */

import { describe, expect, it } from "vitest";
import {
  createEditorClip,
  createEditorDocument,
  type EditorDocument,
  fps,
  validateEditorDocument,
} from "../lib/studio/editor/document";
import { editorBundle } from "../lib/studio/editor/interchange";
import {
  frameRateKey,
  montageFormat,
  montageSize,
  placeMedia,
  placeProduction,
  retimeMontage,
} from "../lib/studio/editor/montage";
import { appendTakes } from "../lib/studio/project-montage";
import { FRAME_RATES } from "../lib/studio/timeline/timebase";
import type { StudioArtifact } from "../lib/studio/types";

function artifact(id: string, kind: StudioArtifact["kind"], prompt = `prompt ${id}`) {
  return {
    id,
    kind,
    path: `/gallery/${id}`,
    fileName: id,
    bytes: 1,
    model: "m",
    prompt,
    createdAt: 1,
  } satisfies StudioArtifact;
}

const clipOf = (doc: EditorDocument, id: string) =>
  doc.clips.find((clip) => clip.artifactId === id);

describe("the montage's format", () => {
  it("names the offered sizes and reads a document back to them", () => {
    expect(montageSize("16:9", "1080p")).toEqual({ width: 1920, height: 1080 });
    expect(montageSize("9:16", "4K")).toEqual({ width: 2160, height: 3840 });
    expect(montageSize("21:9", "1080p")).toEqual({ width: 2520, height: 1080 });
    expect(montageFormat(createEditorDocument())).toEqual({ aspect: "16:9", resolution: "1080p" });
    // A size made elsewhere reads as custom rather than being rounded.
    expect(montageFormat({ width: 1280, height: 721 })).toEqual({});
    expect(frameRateKey(FRAME_RATES["29.97"])).toBe("29.97");
  });

  it("keeps every size even and inside what the renderer accepts", () => {
    for (const aspect of ["16:9", "9:16", "1:1", "4:5", "21:9"] as const)
      for (const resolution of ["720p", "1080p", "4K"] as const) {
        const size = montageSize(aspect, resolution);
        expect(size.width % 2).toBe(0);
        expect(size.height % 2).toBe(0);
        expect(validateEditorDocument({ ...createEditorDocument(), ...size })).toEqual([]);
      }
  });

  it("changes the frame rate without changing the cut's timing in seconds", () => {
    const doc = createEditorDocument();
    const clip = createEditorClip({
      trackId: "picture",
      name: "a",
      artifactId: "a.mp4",
      start: 60,
      duration: 150,
      sourceStart: 30,
      sourceDuration: 300,
      fadeIn: 15,
    });
    clip.properties.opacity = [
      { frame: 0, value: 0 },
      { frame: 90, value: 1 },
    ];
    const at30 = { ...doc, clips: [clip] };
    const at24 = retimeMontage(at30, FRAME_RATES["24"]);
    const moved = at24.clips[0];
    expect(fps(at24)).toBe(24);
    expect(moved.start / 24).toBeCloseTo(60 / 30);
    expect(moved.duration / 24).toBeCloseTo(150 / 30);
    expect(moved.sourceStart).toBe(24);
    expect(moved.fadeIn).toBe(12);
    expect(moved.properties.opacity[1].frame).toBe(72);
    expect(validateEditorDocument(at24)).toEqual([]);
  });

  it("keeps clips that touched touching, at every rate", () => {
    // Lengths rounded on their own leave a black frame or an overlap at a cut.
    const clips = [
      [0, 3],
      [3, 3],
      [6, 146],
      [152, 137],
      [289, 41],
    ].map(([start, duration], index) =>
      createEditorClip({ trackId: "picture", name: `c${index}`, start, duration }),
    );
    for (const key of Object.keys(FRAME_RATES)) {
      const moved = retimeMontage({ ...createEditorDocument(), clips }, FRAME_RATES[key]).clips;
      for (let i = 1; i < moved.length; i += 1)
        expect(moved[i].start, `${key}: cut ${i}`).toBe(moved[i - 1].start + moved[i - 1].duration);
    }
  });

  it("never lets rounding run a clip past the end of its source", () => {
    // Seven frames of a seven-frame source: at 23.976 fps the end rounds to
    // six frames while the source floors to five. The clip gives up a frame.
    const clip = createEditorClip({
      trackId: "picture",
      name: "a",
      artifactId: "a.mp4",
      duration: 7,
      sourceDuration: 7,
    });
    const doc = retimeMontage({ ...createEditorDocument(), clips: [clip] }, FRAME_RATES["23.976"]);
    const moved = doc.clips[0];
    expect(moved.sourceDuration).toBe(5);
    expect(moved.duration).toBe(5);
    expect(validateEditorDocument(doc)).toEqual([]);
  });
});

describe("placing a file", () => {
  it("lands where it was dropped, on the track it was dropped on", () => {
    const { doc, clip } = placeMedia(createEditorDocument(), artifact("a.mp4", "video"), 4, {
      trackId: "picture",
      frame: 90.4,
    });
    expect(clip).toMatchObject({ trackId: "picture", start: 90, duration: 120 });
    expect(doc.clips).toHaveLength(1);
  });

  it("goes to the track of its kind when dropped on the wrong one, after its last clip", () => {
    let doc = createEditorDocument();
    doc = placeMedia(doc, artifact("one.mp3", "speech"), 2).doc;
    const { clip } = placeMedia(doc, artifact("two.mp3", "speech"), 3, {
      trackId: "picture",
      frame: 10,
    });
    // Two lines never talk over each other: the second starts where the
    // first ends.
    expect(clip).toMatchObject({ trackId: "dialogue", start: 60 });
    expect(placeMedia(doc, artifact("s.mp3", "music"), 3).clip.trackId).toBe("music");
    expect(placeMedia(doc, artifact("p.png", "image"), 5).clip).toMatchObject({
      trackId: "picture",
      duration: 150,
      sourceDuration: 86400 * 30,
    });
  });

  it("refuses a locked track of its kind rather than hiding the file elsewhere", () => {
    const doc = createEditorDocument();
    const locked = {
      ...doc,
      tracks: doc.tracks.map((track) =>
        track.id === "music" ? { ...track, locked: true } : track,
      ),
    };
    expect(() => placeMedia(locked, artifact("s.mp3", "music"), 3)).toThrow(/Unlock/);
  });
});

describe("a chain of shots", () => {
  it("is cut where each shot was taken over, when the desk says so", () => {
    const doc = appendTakes(createEditorDocument(), [
      { title: "a", artifactId: "a.mp4", seconds: 12, outSeconds: 9.5 },
      { title: "b", artifactId: "b.mp4", seconds: 12 },
    ]);
    expect(clipOf(doc, "a.mp4")).toMatchObject({ start: 0, duration: 285 });
    expect(clipOf(doc, "b.mp4")).toMatchObject({ start: 285, duration: 360 });
  });
});

describe("a film an app produced", () => {
  const files = new Map([
    ["a.mp4", { artifact: artifact("a.mp4", "video"), seconds: 12 }],
    ["b.mp4", { artifact: artifact("b.mp4", "video"), seconds: 12 }],
    ["line.mp3", { artifact: artifact("line.mp3", "speech", "Get in."), seconds: 2 }],
  ]);

  it("brings back its shots in order, trimmed, and its sound on its lane", () => {
    const start = placeMedia(createEditorDocument(), artifact("x.mp4", "video"), 1).doc;
    const { doc, placed, missing } = placeProduction(
      start,
      {
        name: "Neon alley",
        shots: [{ artifactId: "a.mp4", parentHandoffSeconds: 4.5 }, { artifactId: "b.mp4" }],
        sounds: [{ artifactId: "line.mp3", lane: "dialogue", atSeconds: 2.4 }],
      },
      files,
    );
    expect(placed).toBe(3);
    expect(missing).toBe(0);
    // After what was already there (one second, 30 frames).
    expect(clipOf(doc, "a.mp4")).toMatchObject({ trackId: "picture", start: 30, duration: 135 });
    expect(clipOf(doc, "b.mp4")).toMatchObject({ start: 165, duration: 360 });
    expect(clipOf(doc, "line.mp3")).toMatchObject({ trackId: "dialogue", start: 30 + 72 });
  });

  it("counts what is gone and still opens the rest", () => {
    const { placed, missing } = placeProduction(
      createEditorDocument(),
      {
        name: "Partial",
        shots: [{ artifactId: "vanished.mp4" }, { artifactId: "b.mp4" }],
        sounds: [],
      },
      files,
    );
    expect(placed).toBe(1);
    expect(missing).toBe(1);
  });
});

describe("the editable export", () => {
  it("writes the subtitles of generated lines, and none for music", () => {
    let doc = createEditorDocument();
    doc = placeMedia(doc, artifact("a.mp4", "video"), 12).doc;
    doc = placeMedia(doc, artifact("line.mp3", "speech", "Get in the car."), 2, {
      trackId: "dialogue",
      frame: 30,
    }).doc;
    doc = placeMedia(doc, artifact("score.mp3", "music", "a score"), 12).doc;
    const bundle = editorBundle(
      doc,
      [
        artifact("a.mp4", "video"),
        artifact("line.mp3", "speech", "Get in the car."),
        artifact("score.mp3", "music", "a score"),
      ],
      "Neon alley",
    );
    expect(bundle.name).toBe("Neon alley");
    expect(bundle.subtitles).toEqual([{ atSeconds: 1, untilSeconds: 3, text: "Get in the car." }]);
    // A sound states its own length, not the film's.
    expect(bundle.audio?.music?.[0]).toMatchObject({ sourceDurationSeconds: 12 });
  });

  it("writes no subtitles when nothing is said", () => {
    const doc = placeMedia(createEditorDocument(), artifact("a.mp4", "video"), 12).doc;
    expect(editorBundle(doc, [artifact("a.mp4", "video")], "Quiet")).not.toHaveProperty(
      "subtitles",
    );
  });
});
