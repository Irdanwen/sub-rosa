// Sound effects on the desk (ADR-0111): short foley and ambience from a
// one-line description. Rides the same async music queue as the music desk -
// only the model set, the input rules, and the copy differ. The logic lives in
// `useSoundFxCreation`; this file draws it.

import { t } from "../../lib/i18n";
import type { ReactNode } from "react";
import { modelSubtitle } from "../../lib/studio/model-subtitle";
import type { MediaCatalog } from "../../lib/studio/types";
import { Switch } from "../ui/Switch";
import { SFX_PROMPT_LIMIT, useSoundFxCreation } from "./create/useSoundFxCreation";
import { AudioScene } from "./desk/AudioScene";
import { Filmstrip } from "./desk/Filmstrip";
import { StudioDesk } from "./desk/StudioDesk";
import { JobFailureNotice } from "./JobFailureNotice";
import { SliderField, StudioField } from "./controls";
import { Dock, DockComposer } from "./stage/Dock";
import { ModelPickerChip } from "./stage/ModelPicker";

export function SoundFxStudio({
  catalog,
  tools,
  onOpenGallery,
}: {
  catalog: MediaCatalog;
  tools?: ReactNode;
  onOpenGallery?: () => void;
}) {
  const {
    models,
    modelId,
    setModelId,
    model,
    caps,
    prompt,
    setPrompt,
    autoDuration,
    setAutoDuration,
    setDurationSeconds,
    loop,
    setLoop,
    galleryEpoch,
    effects,
    setEffects,
    landed,
    reveal,
    setReveal,
    job,
    duration,
    costCredits,
    busy,
    wait,
    canSubmit,
    start,
  } = useSoundFxCreation({ catalog });

  const inspector = (
    <>
      {caps.loop ? (
        <StudioField label={t("Seamless loop")} hint={t("The end flows back into the start")}>
          <Switch checked={loop} onCheckedChange={setLoop} aria-label={t("Seamless loop")} />
        </StudioField>
      ) : null}
      <StudioField label={t("Auto duration")} hint={t("Let the model pick")}>
        <Switch
          checked={autoDuration}
          onCheckedChange={setAutoDuration}
          aria-label={t("Auto duration")}
        />
      </StudioField>
      {!autoDuration && caps.durationSeconds ? (
        <SliderField
          label={t("Duration")}
          min={caps.durationSeconds.min}
          max={caps.durationSeconds.max}
          step={caps.durationSeconds.step}
          value={duration}
          onChange={setDurationSeconds}
          format={(value) => `${value}s`}
        />
      ) : null}
    </>
  );

  return (
    <StudioDesk
      tools={tools}
      scene={
        <>
          <AudioScene
            landed={landed}
            newest={effects[0]}
            wait={wait}
            reveal={reveal}
            onRevealEnd={() => setReveal(false)}
            hint={t("Describe a sound. It will play here.")}
          />
          {busy ? (
            <div className="studio-desk-scene-actions">
              <button type="button" className="stage-dock-action" onClick={job.cancel}>
                {t("Stop waiting")}
              </button>
            </div>
          ) : null}
        </>
      }
      notice={
        job.state.phase === "failed" ? (
          <JobFailureNotice
            className="stage-notice"
            retryClassName="stage-dock-action"
            message={job.state.message}
            status={job.state.status}
            model={modelId}
            onRetry={job.canRetry ? job.retry : undefined}
          />
        ) : undefined
      }
      dock={
        <Dock>
          <DockComposer
            value={prompt}
            onChange={setPrompt}
            maxLength={SFX_PROMPT_LIMIT}
            placeholder={t("A heavy wooden door creaks open")}
            ariaLabel={t("Description")}
            cost={costCredits}
            canSend={canSubmit}
            busy={busy}
            onSend={start}
            sendLabel={t("Generate effect")}
            tools={
              <ModelPickerChip
                label={t("Sound effect model")}
                selectedId={model?.id ?? ""}
                entries={models.map((entry) => ({
                  id: entry.id,
                  name: entry.name,
                  subtitle: modelSubtitle(entry),
                }))}
                onSelect={setModelId}
              />
            }
          />
        </Dock>
      }
      inspector={inspector}
      strip={
        <Filmstrip
          kinds={["sfx"]}
          epoch={galleryEpoch}
          pending={busy ? 1 : 0}
          onArtifactsChanged={setEffects}
          onOpenGallery={onOpenGallery}
          onReusePrompt={(artifact) => setPrompt(artifact.prompt)}
        />
      }
    />
  );
}
