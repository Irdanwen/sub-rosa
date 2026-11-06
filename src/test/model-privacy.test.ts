import { describe, expect, it } from "vitest";
import {
  ANONYMOUS_MODEL_DESCRIPTION,
  E2EE_MODEL_DESCRIPTION,
  PRIVATE_MODEL_DESCRIPTION,
  modelPrivacyBadge,
  modelRunsInTee,
  modelSupportsImageInput,
  TEE_ATTESTATION_CAPABILITY,
} from "../lib/model-privacy";
import type { VeniceModelDto } from "../lib/tauri";

// Excess-property checks would reject a `traits` field on the narrowed
// capabilities-only param, so route test shapes through a Partial helper.
const model = (partial: Partial<VeniceModelDto>): Partial<VeniceModelDto> => partial;

describe("model privacy labels", () => {
  it("keeps the published privacy policy when a capability claims stronger protection", () => {
    expect(
      modelPrivacyBadge({
        privacy: "private",
        traits: [],
        capabilities: ["e2ee"],
      }),
    ).toMatchObject({
      mode: "private",
      label: "Private mode",
      description: PRIVATE_MODEL_DESCRIPTION,
    });
  });

  it("reads the e2ee signal from privacy, traits, or capabilities", () => {
    expect(modelPrivacyBadge({ privacy: "e2ee", traits: [] })).toMatchObject({
      mode: "e2ee",
      description: E2EE_MODEL_DESCRIPTION,
    });
    expect(modelPrivacyBadge({ privacy: "", traits: ["e2ee"] })?.mode).toBe("e2ee");
    expect(modelPrivacyBadge({ privacy: "", traits: [], capabilities: ["E2EE"] })?.mode).toBe(
      "e2ee",
    );
  });

  it("uses private mode for private models even when they are anonymized", () => {
    expect(modelPrivacyBadge({ privacy: "private", traits: ["anonymized"] })).toMatchObject({
      mode: "private",
      label: "Private mode",
      description: PRIVATE_MODEL_DESCRIPTION,
    });
  });

  it("uses anonymous mode for anonymous-only models", () => {
    expect(modelPrivacyBadge({ privacy: "anonymous", traits: [] })).toMatchObject({
      mode: "anonymous",
      label: "Anonymous mode",
      description: ANONYMOUS_MODEL_DESCRIPTION,
    });
  });

  it("does not label models without a privacy signal", () => {
    expect(modelPrivacyBadge({ privacy: "OpenAI", traits: ["prompt"] })).toBe(undefined);
  });

  it("never upgrades anonymized requests from stale private or encrypted traits", () => {
    expect(
      modelPrivacyBadge({
        privacy: " Anonymized ",
        traits: ["private", "e2ee"],
        capabilities: ["e2ee"],
      }),
    ).toMatchObject({ mode: "anonymous" });
  });

  it("makes no claim for an unknown explicit policy, even with private traits", () => {
    expect(
      modelPrivacyBadge({ privacy: "new-policy", traits: ["private", "e2ee"] }),
    ).toBeUndefined();
  });
});

describe("model image input support", () => {
  it("is true when the authoritative supportsVision capability is present", () => {
    expect(modelSupportsImageInput({ capabilities: ["supportsVision"] })).toBe(true);
  });

  it("recognizes a real vision model (Fable/Kimi shape: vision + tools)", () => {
    expect(
      modelSupportsImageInput({
        capabilities: ["supportsFunctionCalling", "supportsVision", "supportsMultipleImages"],
      }),
    ).toBe(true);
  });

  it("ignores descriptive traits — a 'multimodal' trait is not vision (JUN-165)", () => {
    // Marketing/descriptive traits conflate image OUTPUT with image INPUT, so
    // they must never make a non-vision model look vision-capable, or the
    // image-attach fallback would switch to a model that can't read the image.
    expect(
      modelSupportsImageInput(
        model({
          capabilities: ["supportsFunctionCalling"],
          traits: ["multimodal"],
        }),
      ),
    ).toBe(false);
    expect(
      modelSupportsImageInput(model({ capabilities: [], traits: ["multimodal", "uncensored"] })),
    ).toBe(false);
  });

  it("is false for a non-vision model (GLM 5.2 shape: tools, no vision)", () => {
    expect(
      modelSupportsImageInput({
        capabilities: ["supportsFunctionCalling", "supportsReasoning", "supportsWebSearch"],
      }),
    ).toBe(false);
  });

  it("is false when no capabilities are reported", () => {
    expect(modelSupportsImageInput({})).toBe(false);
    expect(modelSupportsImageInput({ capabilities: [] })).toBe(false);
  });
});

describe("a model that runs in a TEE", () => {
  it("is one the catalog lists with TEE attestation, or as end-to-end encrypted", () => {
    expect(TEE_ATTESTATION_CAPABILITY).toBe("supportsTeeAttestation");
    // The `e2ee-` builds are published as private, with the attestation.
    expect(
      modelRunsInTee({
        privacy: "private",
        traits: [],
        capabilities: ["supportsFunctionCalling", "supportsTeeAttestation"],
      }),
    ).toBe(true);
    expect(modelRunsInTee({ privacy: "e2ee", traits: [], capabilities: [] })).toBe(true);
    expect(
      modelRunsInTee({ privacy: "private", traits: [], capabilities: ["supportsFunctionCalling"] }),
    ).toBe(false);
    expect(modelRunsInTee({ privacy: "anonymized", traits: ["tee"], capabilities: [] })).toBe(
      false,
    );
  });
});
