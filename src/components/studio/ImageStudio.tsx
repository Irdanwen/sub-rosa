// Image on the desk (ADR-0111): make a picture, upscale one, cut one out.
// Retouching and composing are tools of this tab too, with rooms of their
// own (RetouchStudio, ComposeStudio); StudioView switches to them. Sync
// generation returns base64 directly; heavy models go through the async queue
// (see generate-image.ts). Every result lands in the on-disk gallery. The
// logic lives in `useImageCreation`; this file draws it.

import { t } from "../../lib/i18n";
import { modelSubtitle } from "../../lib/studio/model-subtitle";
import type { MediaCatalog } from "../../lib/studio/types";
import { Select } from "../ui/Select";
import { Switch } from "../ui/Switch";
import { useImageCreation } from "./create/useImageCreation";
import { Filmstrip } from "./desk/Filmstrip";
import { StudioDesk } from "./desk/StudioDesk";
import { GalleryPicker } from "./GalleryPicker";
import { PillGroup, SliderField, StudioField } from "./controls";
import { Dock, DockComposer } from "./stage/Dock";
import { DockSelectChip } from "./stage/DockChip";
import { ModelPickerChip } from "./stage/ModelPicker";
import { StageScene } from "./stage/Scene";

/** The tools of the Image tab. Retouch and compose open rooms of their own. */
export type ImageTool = "create" | "retouch" | "compose" | "upscale" | "cutout";

/** "16:9" reads as it is; a resolution reads in capitals ("2K"). */
function formatOption(option: string) {
  return option.toUpperCase();
}

export function ImageStudio({
  catalog,
  tool,
  tools,
  onWorking,
  onOpenGallery,
}: {
  catalog: MediaCatalog;
  tool: "create" | "upscale" | "cutout";
  /** The tool switch, drawn above the scene. */
  tools: React.ReactNode;
  /** How many renders this desk has in flight: a synchronous image writes no
   * job row, so the header learns of it from here. */
  onWorking?: (count: number) => void;
  onOpenGallery?: () => void;
}) {
  const {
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
  } = useImageCreation({ catalog, tool, onWorking });
  const idle =
    tool === "create"
      ? {
          seed: "image-generate",
          hint: t("Describe an image. It will appear here."),
          recall: newest
            ? {
                label: t("Last creation"),
                thumb: newestThumb?.src,
                onRecall: () => void recallNewest(),
              }
            : undefined,
        }
      : {
          seed: `image-${tool}`,
          hint:
            tool === "upscale" ? t("Pick an image to enlarge.") : t("Pick an image to cut out."),
        };

  const scene = (
    <StageScene
      aspect={tool === "create" ? effectiveAspect || "1:1" : "1:1"}
      result={sceneResult}
      wait={wait}
      waitLabel={t("Rendering")}
      reveal={reveal}
      onRevealEnd={() => setReveal(false)}
      idle={idle}
    />
  );

  const sourceActions = (
    <div className="stage-dock-actions studio-desk-source">
      <button
        type="button"
        className="stage-dock-action"
        onClick={() => fileInputRef.current?.click()}
      >
        {source ? t("Replace image") : t("Choose an image")}
      </button>
      <button type="button" className="stage-dock-action" onClick={() => setPicking(true)}>
        {t("From the gallery")}
      </button>
      <input
        ref={fileInputRef}
        type="file"
        accept="image/png,image/jpeg,image/webp"
        hidden
        onChange={(event) => {
          onPickFile(event.target.files?.[0]);
          event.target.value = "";
        }}
      />
    </div>
  );

  const dock =
    tool === "create" ? (
      <Dock>
        <DockComposer
          value={prompt}
          onChange={setPrompt}
          maxLength={promptLimit}
          placeholder={t("Describe the image to generate")}
          ariaLabel={t("Prompt")}
          cost={totalCost}
          canSend={Boolean(model && prompt.trim())}
          busy={busy}
          onSend={() => void generate()}
          sendLabel={t("Generate")}
          tools={
            <>
              <ModelPickerChip
                label={t("Image model")}
                selectedId={model?.id ?? ""}
                pinnedId={recommendedId}
                entries={generateModels
                  .filter((entry) => !entry.offline)
                  .map((entry) => ({
                    id: entry.id,
                    name: entry.name,
                    subtitle: modelSubtitle(entry),
                    tags: entry.id === recommendedId ? [{ label: t("Recommended") }] : undefined,
                  }))}
                onSelect={chooseModel}
              />
              {aspectOptions.length > 0 ? (
                <DockSelectChip
                  label={t("Aspect ratio")}
                  value={effectiveAspect}
                  options={aspectOptions}
                  onChange={setAspectRatio}
                />
              ) : null}
              {resolutionOptions.length > 0 ? (
                <DockSelectChip
                  label={t("Resolution")}
                  value={effectiveResolution}
                  options={resolutionOptions}
                  onChange={setResolution}
                  format={formatOption}
                />
              ) : null}
            </>
          }
          blocker={
            busy ? undefined : !model ? { text: t("Choose an image model first.") } : undefined
          }
        />
      </Dock>
    ) : (
      <Dock>
        <DockComposer
          canSend={Boolean(source)}
          busy={busy}
          onSend={() => void (tool === "upscale" ? runUpscale() : runCutout())}
          sendLabel={tool === "upscale" ? t("Upscale") : t("Remove background")}
          tools={
            tool === "upscale" ? (
              <DockSelectChip
                label={t("Upscale factor")}
                value={upscaleScale}
                options={["2", "3", "4"]}
                onChange={setUpscaleScale}
                format={(option) => `x${option}`}
              />
            ) : undefined
          }
          blocker={
            busy || source
              ? undefined
              : {
                  text:
                    tool === "upscale"
                      ? t("Pick an image to enlarge (at least 256 by 256 pixels).")
                      : t("Pick an image; the background lifts out into a transparent PNG."),
                }
          }
        >
          {sourceActions}
        </DockComposer>
      </Dock>
    );

  const inspector =
    tool === "create" ? (
      <>
        <StudioField label={t("Negative prompt")}>
          <textarea
            className="studio-textarea"
            rows={2}
            value={negativePrompt}
            placeholder={t("What to avoid (optional)")}
            onChange={(event) => setNegativePrompt(event.target.value)}
          />
        </StudioField>
        {!comparing ? (
          <SliderField
            label={t("Variants")}
            min={1}
            max={4}
            step={1}
            value={variants}
            onChange={setVariants}
          />
        ) : null}
        {maxSteps > 1 ? (
          <SliderField
            label={t("Steps")}
            min={1}
            max={maxSteps}
            step={1}
            value={steps > 0 ? Math.min(steps, maxSteps) : (constraints?.steps?.default ?? 1)}
            onChange={setSteps}
          />
        ) : null}
        <StudioField
          label={t("Compare models")}
          hint={
            comparing
              ? t("{count} render side by side", { count: compareModels.length + 1 })
              : t("Optional")
          }
        >
          <div className="studio-upload">
            {compareModels.length > 0 ? (
              <div className="studio-compare-chips">
                {compareModels.map((entry) => (
                  <button
                    key={entry.id}
                    type="button"
                    className="studio-compare-chip"
                    aria-label={t("Stop comparing with {model}", { model: entry.name })}
                    onClick={() =>
                      setCompareIds((current) => current.filter((id) => id !== entry.id))
                    }
                  >
                    <span>{entry.name}</span>
                    <span aria-hidden>x</span>
                  </button>
                ))}
              </div>
            ) : null}
            <Select
              value={null}
              placeholder={t("Add a model to compare")}
              ariaLabel={t("Add a model to compare")}
              onChange={(id) =>
                setCompareIds((current) => (current.includes(id) ? current : [...current, id]))
              }
              options={generateModels
                .filter((entry) => entry.id !== modelId && !compareIds.includes(entry.id))
                .map((entry) => ({ value: entry.id, label: entry.name }))}
            />
          </div>
        </StudioField>
        {styles.length > 0 ? (
          <StudioField label={t("Style")}>
            <Select
              value={stylePreset}
              placeholder={t("None")}
              ariaLabel={t("Style preset")}
              onChange={setStylePreset}
              options={[
                { value: "", label: t("None") },
                ...styles.map((style) => ({ value: style, label: style })),
              ]}
            />
          </StudioField>
        ) : null}
        <StudioField label={t("Seed")} hint={t("Blank for random")}>
          <input
            className="studio-input"
            inputMode="numeric"
            value={seed}
            placeholder={t("Random")}
            aria-label={t("Seed")}
            onChange={(event) => setSeed(event.target.value.replace(/[^0-9]/g, ""))}
          />
        </StudioField>
        <StudioField label={t("Improve prompt")} hint={t("AI expands it first")}>
          <Switch
            checked={improvePrompt}
            onCheckedChange={setImprovePrompt}
            aria-label={t("Improve the prompt before generating")}
          />
        </StudioField>
        <StudioField label={t("Format")}>
          <PillGroup
            options={[{ value: "png" }, { value: "webp" }, { value: "jpeg" }]}
            value={format}
            onChange={setFormat}
            ariaLabel={t("Image format")}
          />
        </StudioField>
        <StudioField label={t("Hide watermark")}>
          <Switch
            checked={hideWatermark}
            onCheckedChange={setHideWatermark}
            aria-label={t("Hide watermark")}
          />
        </StudioField>
        <StudioField label={t("Embed metadata")} hint={t("Prompt in EXIF")}>
          <Switch
            checked={embedExif}
            onCheckedChange={setEmbedExif}
            aria-label={t("Embed prompt metadata")}
          />
        </StudioField>
      </>
    ) : tool === "upscale" ? (
      <StudioField label={t("Enhance")} hint={t("AI detail pass")}>
        <Switch
          checked={upscaleEnhance}
          onCheckedChange={setUpscaleEnhance}
          aria-label={t("Enhance while upscaling")}
        />
      </StudioField>
    ) : undefined;

  return (
    <>
      <StudioDesk
        tools={tools}
        scene={scene}
        notice={
          error ? (
            <div className="stage-notice" data-tone="error" role="alert">
              <span>{error}</span>
              <button
                type="button"
                className="stage-dock-action"
                onClick={() => setError(undefined)}
              >
                {t("Dismiss")}
              </button>
            </div>
          ) : undefined
        }
        dock={dock}
        inspector={inspector}
        strip={
          <Filmstrip
            kinds={["image"]}
            epoch={galleryEpoch}
            pending={busy && tool === "create" ? inFlight : 0}
            onArtifactsChanged={setArtifacts}
            onOpenGallery={onOpenGallery}
            onReusePrompt={(artifact) => setPrompt(artifact.prompt)}
          />
        }
      />
      {picking ? (
        <GalleryPicker
          onClose={() => setPicking(false)}
          description={t("Pick an image you have already produced.")}
          onPick={(dataUri) => setSource(dataUri)}
        />
      ) : null}
    </>
  );
}
