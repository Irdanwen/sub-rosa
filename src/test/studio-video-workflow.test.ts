/**
 * The creation panel's Workflow menu offers every way to make a clip, and
 * says why one is out of reach rather than hiding it (ADR-0170).
 */

import { describe, expect, it } from "vitest";
import { videoWorkflowOptions } from "../components/studio/create/video-workflow";

const reasons = (options: ReturnType<typeof videoWorkflowOptions>) =>
  Object.fromEntries(options.map((option) => [option.step, option.reason]));

describe("the Workflow menu", () => {
  it("offers all five, in order, whatever the model", () => {
    expect(
      videoWorkflowOptions({ familiesOffered: 1, editsClips: false, hasClip: false }).map(
        (option) => option.step,
      ),
    ).toEqual(["reference", "keyframe", "takes", "edit", "extend"]);
  });

  it("opens everything for a model that takes pictures and references, with a clip to continue", () => {
    const options = videoWorkflowOptions({
      family: { name: "Kling", imageModel: {}, referenceModel: {} },
      familiesOffered: 3,
      editsClips: true,
      hasClip: true,
    });
    expect(options.every((option) => option.reason === undefined)).toBe(true);
  });

  it("names the model that cannot, and says what to do first", () => {
    const options = videoWorkflowOptions({
      family: { name: "Wan" },
      familiesOffered: 1,
      editsClips: false,
      hasClip: false,
    });
    expect(reasons(options)).toEqual({
      reference: "Wan does not take reference pictures.",
      keyframe: "Wan cannot start from a picture.",
      takes: "Only one video model is offered here.",
      edit: "No model here can edit a clip.",
      extend: "Make a clip first: Extend continues the last one.",
    });
  });

  it("keeps Extend out of reach of a model that cannot start from the clip's last frame", () => {
    const options = videoWorkflowOptions({
      family: { name: "Wan", referenceModel: {} },
      familiesOffered: 2,
      editsClips: true,
      hasClip: true,
    });
    expect(reasons(options).extend).toBe("Wan cannot start from a picture.");
    expect(reasons(options).reference).toBeUndefined();
  });
});
