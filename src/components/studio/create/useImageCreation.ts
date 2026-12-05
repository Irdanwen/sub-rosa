// The image desk's logic, without its screen: the model and its settings,
// the side-by-side comparison, the upscale and cutout source, the render clock
// and what landed. `ImageStudio` draws it; the creation panel reuses it.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { artifactDataUrl, useArtifactThumbnail } from "../../../lib/artifact-media";
import { t } from "../../../lib/i18n";
import { saveArtifactFromBase64 } from "../../../lib/studio/artifacts";
import {
  defaultImageModel,
  estimateCostCredits,
  imageGenerationModels,
  PREFERRED_IMAGE_MODELS,
  rememberImageModel,
} from "../../../lib/studio/catalog";
import { MediaError, mediaGet, mediaRaw } from "../../../lib/studio/client";
import { removeBackground } from "../../../lib/studio/edit-image";
import { enhanceImagePrompt } from "../../../lib/studio/enhance-prompt";
import { useCreationPlace } from "../../../lib/studio/creation-place";
import {
  compareBodies,
  generateImages,
  queueIntoProject,
} from "../../../lib/studio/generate-image";
import { beginRenders } from "../../../lib/studio/media-jobs-live";
import { takeImagePrompt } from "../../../lib/studio/prompt-handoff";
import { estimateRenderMs, rememberRenderMs, renderEtaKey } from "../../../lib/studio/render-eta";
import type { MediaCatalog, StudioArtifact } from "../../../lib/studio/types";
import { effectiveOption } from "../controls";
import type { StageResult } from "../stage/Scene";
import type { StageWait } from "../stage/Veil";

export type ImageFormat = "png" | "webp" | "jpeg";

export function useImageCreation({
  catalog,
  tool,
}: {
  catalog: MediaCatalog;
  tool: "create" | "upscale" | "cutout";
}) {
  const generateModels = useMemo(() => imageGenerationModels(catalog), [catalog]);
  const [modelId, setModelId] = useState(() => defaultImageModel(catalog)?.id ?? "");
  const model = generateModels.find((entry) => entry.id === modelId);
  const constraints = model?.constraints;
  /** The model this app recommends, pinned first in the picker. */
  const recommendedId = PREFERRED_IMAGE_MODELS.find((id) =>
    generateModels.some((entry) => entry.id === id),
  );

  // Opens with what the chat handed over, when it handed something over.
  const [prompt, setPrompt] = useState(() => takeImagePrompt() ?? "");
  const [negativePrompt, setNegativePrompt] = useState("");
  const [aspectRatio, setAspectRatio] = useState("");
  const [resolution, setResolution] = useState("");
  const [steps, setSteps] = useState(0);
  const [variants, setVariants] = useState(1);
  // Side-by-side comparison: extra models that render the same prompt, one
  // image each, next to the main model's output.
  const [compareIds, setCompareIds] = useState<string[]>([]);
  const [seed, setSeed] = useState("");
  const [stylePreset, setStylePreset] = useState("");
  const [styles, setStyles] = useState<string[]>([]);
  const [format, setFormat] = useState<ImageFormat>("png");
  const [hideWatermark, setHideWatermark] = useState(true);
  const [embedExif, setEmbedExif] = useState(false);
  const [improvePrompt, setImprovePrompt] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | undefined>(undefined);
  const [artifacts, setArtifacts] = useState<StudioArtifact[]>([]);
  const [galleryEpoch, setGalleryEpoch] = useState(0);

  // Upscale and cutout share one source image.
  const [source, setSource] = useState("");
  const [upscaleScale, setUpscaleScale] = useState("2");
  const [upscaleEnhance, setUpscaleEnhance] = useState(false);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [picking, setPicking] = useState(false);

  /** The render in progress, for the veil over the scene. */
  const [wait, setWait] = useState<StageWait | undefined>(undefined);
  /** What was last made here, and whether its wipe has played. */
  const [lastResult, setLastResult] = useState<StageResult | undefined>(undefined);
  const [reveal, setReveal] = useState(false);

  // Style presets are a nicety the backend may not expose: hide the control
  // when the request fails rather than surfacing an error.
  useEffect(() => {
    let cancelled = false;
    mediaGet<{ data?: string[] }>("/image/styles")
      .then((response) => {
        if (!cancelled && Array.isArray(response?.data)) setStyles(response.data);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);

  const aspectOptions = constraints?.aspectRatios ?? [];
  const resolutionOptions = constraints?.resolutions ?? [];
  const maxSteps = constraints?.steps?.max ?? 0;
  const promptLimit = constraints?.promptCharacterLimit;
  const effectiveAspect = effectiveOption(aspectOptions, aspectRatio);
  const effectiveResolution = effectiveOption(resolutionOptions, resolution);
  const compareModels = useMemo(
    () =>
      compareIds
        .filter((id) => id !== modelId)
        .map((id) => generateModels.find((entry) => entry.id === id))
        .filter((entry): entry is NonNullable<typeof entry> => Boolean(entry)),
    [compareIds, modelId, generateModels],
  );
  const comparing = compareModels.length > 0;
  const costCredits = model
    ? estimateCostCredits(model, { multiplier: catalog.priceMultiplier })
    : undefined;
  const totalCost = comparing
    ? [model, ...compareModels].reduce<number | undefined>((sum, entry) => {
        if (!entry) return sum;
        const each = estimateCostCredits(entry, { multiplier: catalog.priceMultiplier });
        if (each === undefined) return sum;
        return (sum ?? 0) + each;
      }, undefined)
    : costCredits !== undefined
      ? costCredits * variants
      : undefined;
  const inFlight = busy
    ? tool === "create"
      ? comparing
        ? compareModels.length + 1
        : variants
      : 1
    : 0;

  /** Start the clock: the veil shows it, and the estimate is this machine's
   * median for this kind of render. */
  const beginWait = useCallback((key: string, seedText: string, label?: string) => {
    const startedAt = Date.now();
    setWait({
      seed: seedText,
      phase: "processing",
      startedAt,
      estimateMs: estimateRenderMs(key),
      label,
    });
    return { key, startedAt };
  }, []);
  /** A result landed: remember how long it took, put it on the scene, wipe. */
  const landResult = useCallback((timer: { key: string; startedAt: number }, src: string) => {
    rememberRenderMs(timer.key, Date.now() - timer.startedAt);
    setLastResult({ kind: "image", src });
    setReveal(true);
  }, []);

  // Drawn in a project's creation space, what is made here is filed there;
  // a picture that goes through the queue names the project to its row.
  const creation = useCreationPlace();
  const queue = useMemo(
    () => (creation ? queueIntoProject(creation.project) : undefined),
    [creation],
  );
  const registerResults = useCallback(
    async (images: string[], usedModel: string, usedPrompt: string, extension = "png") => {
      for (const base64 of images) {
        const saved = await saveArtifactFromBase64(base64, extension, {
          kind: "image",
          model: usedModel,
          prompt: usedPrompt,
        });
        await creation?.file(saved.id);
      }
      setGalleryEpoch((epoch) => epoch + 1);
    },
    [creation],
  );

  const generate = useCallback(async () => {
    if (!model || !prompt.trim() || busy) return;
    setBusy(true);
    setError(undefined);
    // A synchronous image writes no job row: the header counts it from here,
    // for as long as the request lives, even once the desk is left.
    const release = beginRenders(comparing ? compareModels.length + 1 : variants, creation?.key);
    const timer = beginWait(renderEtaKey("image", model.id), `${model.id}${prompt}`);
    try {
      // Optional AI pass that expands the prompt before generation. Best
      // effort: a failure falls back to the prompt as typed.
      const usedPrompt = improvePrompt
        ? await enhanceImagePrompt(prompt.trim(), catalog)
        : prompt.trim();
      if (comparing) {
        // Comparison run: the same prompt across every selected model, one
        // image each; per-model settings are limited to what each supports.
        const runs = compareBodies([model, ...compareModels], usedPrompt, {
          negativePrompt,
          seed: seed.trim() && Number.isFinite(Number(seed)) ? Number(seed) : undefined,
          aspectRatio: effectiveAspect || undefined,
        });
        const settled = await Promise.allSettled(
          runs.map(async ({ model: target, body }) => {
            const images = await generateImages(target.id, body, undefined, queue);
            if (images.length === 0) {
              throw new MediaError("The backend returned no image.", { status: 200 });
            }
            await registerResults(images, target.id, usedPrompt);
            return images[0];
          }),
        );
        const first = settled.find(
          (result): result is PromiseFulfilledResult<string> => result.status === "fulfilled",
        );
        if (first) landResult(timer, `data:image/png;base64,${first.value}`);
        const failed = settled
          .map((result, index) => (result.status === "rejected" ? runs[index].model : undefined))
          .filter((entry): entry is NonNullable<typeof entry> => Boolean(entry));
        if (failed.length === settled.length) {
          const firstFailure = settled.find(
            (result): result is PromiseRejectedResult => result.status === "rejected",
          );
          throw (
            firstFailure?.reason ?? new MediaError(t("The generation failed."), { status: 200 })
          );
        }
        if (failed.length > 0) {
          setError(
            t("Some models failed: {models}.", {
              models: failed.map((entry) => entry.name).join(", "),
            }),
          );
        }
        return;
      }
      const body: Record<string, unknown> = {
        model: model.id,
        prompt: usedPrompt,
        variants,
        format,
        hide_watermark: hideWatermark,
        safe_mode: false,
      };
      if (embedExif) body.embed_exif_metadata = true;
      if (negativePrompt.trim()) body.negative_prompt = negativePrompt.trim();
      if (effectiveAspect) body.aspect_ratio = effectiveAspect;
      if (effectiveResolution) body.resolution = effectiveResolution;
      if (maxSteps > 0 && steps > 0) body.steps = steps;
      if (seed.trim() && Number.isFinite(Number(seed))) body.seed = Number(seed);
      if (stylePreset) body.style_preset = stylePreset;
      const images = await generateImages(model.id, body, undefined, queue);
      if (images.length === 0) {
        throw new MediaError("The backend returned no image.", { status: 200 });
      }
      await registerResults(images, model.id, usedPrompt, format);
      landResult(timer, `data:image/${format};base64,${images[0]}`);
    } catch (generateError) {
      setError(
        generateError instanceof Error ? generateError.message : t("The generation failed."),
      );
    } finally {
      setWait(undefined);
      setBusy(false);
      release();
    }
  }, [
    model,
    prompt,
    busy,
    comparing,
    compareModels,
    catalog,
    improvePrompt,
    format,
    hideWatermark,
    embedExif,
    variants,
    negativePrompt,
    effectiveAspect,
    effectiveResolution,
    maxSteps,
    steps,
    seed,
    stylePreset,
    registerResults,
    beginWait,
    landResult,
    queue,
    creation,
  ]);

  const runUpscale = useCallback(async () => {
    if (!source || busy) return;
    setBusy(true);
    setError(undefined);
    const release = beginRenders(1, creation?.key);
    const timer = beginWait(
      renderEtaKey("upscale", `x${upscaleScale}`),
      source.slice(-64),
      t("Upscaling"),
    );
    try {
      // Upscale wants raw base64, without the data-URI prefix edit uses.
      const rawBase64 = source.replace(/^data:[^,]*,/, "");
      const response = await mediaRaw("/image/upscale", {
        image: rawBase64,
        scale: Number(upscaleScale),
        enhance: upscaleEnhance,
      });
      if (!response.ok || !response.bodyBase64) {
        throw new MediaError("The upscale did not return an image.", {
          status: response.status,
        });
      }
      await registerResults([response.bodyBase64], "upscaler", "Upscale");
      landResult(timer, `data:image/png;base64,${response.bodyBase64}`);
      setSource("");
    } catch (upscaleError) {
      setError(upscaleError instanceof Error ? upscaleError.message : t("The upscale failed."));
    } finally {
      setWait(undefined);
      setBusy(false);
      release();
    }
  }, [
    source,
    busy,
    upscaleScale,
    upscaleEnhance,
    registerResults,
    beginWait,
    landResult,
    creation,
  ]);

  const runCutout = useCallback(async () => {
    if (!source || busy) return;
    setBusy(true);
    setError(undefined);
    const release = beginRenders(1, creation?.key);
    const timer = beginWait(
      renderEtaKey("cutout", "background-remover"),
      source.slice(-64),
      t("Removing the background"),
    );
    try {
      const image = await removeBackground(source);
      await registerResults([image], "background-remover", "Background removed");
      landResult(timer, `data:image/png;base64,${image}`);
      setSource("");
    } catch (cutoutError) {
      setError(cutoutError instanceof Error ? cutoutError.message : t("The cutout failed."));
    } finally {
      setWait(undefined);
      setBusy(false);
      release();
    }
  }, [source, busy, registerResults, beginWait, landResult, creation]);

  const onPickFile = useCallback((file: File | undefined) => {
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") setSource(reader.result);
    };
    reader.readAsDataURL(file);
  }, []);

  // The scene. Nothing made in this session leaves the canvas blank: the
  // newest picture in the gallery shown here would read as the answer to a
  // prompt not yet written. It comes back on request.
  const newest = artifacts[0] ?? null;
  const newestThumb = useArtifactThumbnail(tool === "create" && !lastResult ? newest : null);
  const recallNewest = useCallback(async () => {
    if (!newest) return;
    try {
      setLastResult({ kind: "image", src: await artifactDataUrl(newest) });
    } catch {
      // The gallery is one tab away; a recall that cannot read is no loss.
    }
  }, [newest]);
  const sceneResult: StageResult | undefined =
    tool !== "create" && source
      ? { kind: "image", src: source, alt: t("Picked image") }
      : lastResult;

  /** Pick the model and remember it for the next visit. */
  const chooseModel = useCallback((id: string) => {
    setModelId(id);
    rememberImageModel(id);
  }, []);

  return {
    generateModels,
    modelId,
    model,
    constraints,
    recommendedId,
    chooseModel,
    prompt,
    setPrompt,
    negativePrompt,
    setNegativePrompt,
    setAspectRatio,
    setResolution,
    steps,
    setSteps,
    variants,
    setVariants,
    compareIds,
    setCompareIds,
    seed,
    setSeed,
    stylePreset,
    setStylePreset,
    styles,
    format,
    setFormat,
    hideWatermark,
    setHideWatermark,
    embedExif,
    setEmbedExif,
    improvePrompt,
    setImprovePrompt,
    busy,
    error,
    setError,
    setArtifacts,
    galleryEpoch,
    source,
    setSource,
    upscaleScale,
    setUpscaleScale,
    upscaleEnhance,
    setUpscaleEnhance,
    fileInputRef,
    picking,
    setPicking,
    wait,
    reveal,
    setReveal,
    aspectOptions,
    resolutionOptions,
    maxSteps,
    promptLimit,
    effectiveAspect,
    effectiveResolution,
    compareModels,
    comparing,
    totalCost,
    inFlight,
    generate,
    runUpscale,
    runCutout,
    onPickFile,
    newest,
    newestThumb,
    recallNewest,
    sceneResult,
  };
}
