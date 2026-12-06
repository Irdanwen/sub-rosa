// Speech studio: text to speech as a first-class surface (not just the
// workflow node). Two rails (ADR-0076): a `tts` model answers in one call; a
// speaking model of the music queue (ElevenLabs TTS v3/v4, Seed Audio) is a
// durable job Rust polls, downloads and announces. The logic lives in
// `useSpeechCreation`; this file draws it.

import { t } from "../../lib/i18n";
import type { ReactNode } from "react";
import { clonedVoiceRef } from "../../lib/studio/cloned-voices";
import { AUDIO_TAGS } from "../../lib/studio/speech";
import { modelSubtitle } from "../../lib/studio/model-subtitle";
import type { MediaCatalog } from "../../lib/studio/types";
import { ClonedVoiceDialog } from "./ClonedVoiceDialog";
import { useSpeechCreation } from "./create/useSpeechCreation";
import { AudioScene } from "./desk/AudioScene";
import { Filmstrip } from "./desk/Filmstrip";
import { StudioDesk } from "./desk/StudioDesk";
import { JobFailureNotice } from "./JobFailureNotice";
import { PillGroup, SliderField, StudioField } from "./controls";
import { Dock, DockComposer } from "./stage/Dock";
import { DockSelectChip } from "./stage/DockChip";
import { ModelPickerChip } from "./stage/ModelPicker";

export function SpeechStudio({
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
    setModelId,
    model,
    caps,
    setVoice,
    voiceId,
    setVoiceId,
    cloned,
    voicesOpen,
    setVoicesOpen,
    voiceOptions,
    listedVoice,
    text,
    setText,
    setSpeed,
    effectiveSpeed,
    setFormat,
    format,
    busy,
    error,
    galleryEpoch,
    narrations,
    setNarrations,
    landed,
    reveal,
    setReveal,
    textRef,
    rememberedIds,
    job,
    working,
    wait,
    costCredits,
    canSubmit,
    generate,
    cancel,
    addTag,
  } = useSpeechCreation({ catalog });

  const inspector = (
    <>
      {caps.cloning && model ? (
        <StudioField label={t("Your voices")} hint={t("Made from a sample of your own voice")}>
          <button type="button" className="btn btn-secondary" onClick={() => setVoicesOpen(true)}>
            {cloned.voices.length > 0 ? t("Manage your voices") : t("Make your voice")}
          </button>
          <ClonedVoiceDialog
            open={voicesOpen}
            onClose={() => setVoicesOpen(false)}
            model={model}
            cloning={caps.cloning}
            voices={cloned.voices}
            onChanged={(created) => {
              void cloned.reload();
              if (created) {
                setVoice(clonedVoiceRef(created.id));
                setVoicesOpen(false);
              }
            }}
          />
        </StudioField>
      ) : null}
      {caps.customVoiceId ? (
        <StudioField label={t("Your ElevenLabs voice")} hint={t("From your ElevenLabs library")}>
          <input
            className="studio-input"
            value={voiceId}
            list="studio-voice-ids"
            spellCheck={false}
            autoComplete="off"
            placeholder={t("Voice ID (optional)")}
            aria-label={t("ElevenLabs Voice ID")}
            onChange={(event) => setVoiceId(event.target.value)}
          />
          <datalist id="studio-voice-ids">
            {rememberedIds.map((id) => (
              <option key={id} value={id} />
            ))}
          </datalist>
        </StudioField>
      ) : null}
      {caps.audioTags ? (
        <StudioField label={t("Expression")} hint={t("Performed, not read aloud")}>
          <div className="studio-pills">
            {AUDIO_TAGS.map((tag) => (
              <button key={tag} type="button" className="studio-pill" onClick={() => addTag(tag)}>
                {tag}
              </button>
            ))}
          </div>
        </StudioField>
      ) : null}
      {caps.speed && effectiveSpeed !== undefined ? (
        <SliderField
          label={t("Speed")}
          min={caps.speed.min}
          max={caps.speed.max}
          step={caps.speed.step}
          value={effectiveSpeed}
          onChange={setSpeed}
          format={(value) => `x${Math.round(value * 100) / 100}`}
        />
      ) : null}
      {caps.formats.length > 0 ? (
        <StudioField label={t("Format")}>
          <PillGroup
            options={caps.formats.map((entry) => ({ value: entry }))}
            value={format}
            onChange={setFormat}
            ariaLabel={t("Audio format")}
          />
        </StudioField>
      ) : null}
    </>
  );

  const voiceLabel = (value: string) =>
    voiceOptions.find((option) => option.value === value)?.label ?? value;

  return (
    <StudioDesk
      tools={tools}
      scene={
        <>
          <AudioScene
            landed={landed}
            newest={narrations[0]}
            wait={wait}
            reveal={reveal}
            onRevealEnd={() => setReveal(false)}
            hint={t("Type a text. Its voice-over will play here.")}
          />
          {working ? (
            <div className="studio-desk-scene-actions">
              <button
                type="button"
                className="stage-dock-action"
                onClick={busy ? cancel : job.cancel}
              >
                {busy ? t("Cancel") : t("Stop waiting")}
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
            model={model?.id}
            onRetry={job.canRetry ? job.retry : undefined}
          />
        ) : error ? (
          <p className="stage-notice" data-tone="error" role="alert">
            {error}
          </p>
        ) : undefined
      }
      dock={
        <Dock>
          <DockComposer
            value={text}
            onChange={setText}
            maxLength={caps.inputLimit}
            placeholder={t("Type or paste the text to narrate")}
            ariaLabel={t("Text")}
            cost={costCredits}
            canSend={canSubmit}
            busy={working}
            onSend={() => void generate()}
            sendLabel={t("Generate speech")}
            fieldRef={textRef}
            tools={
              <>
                <ModelPickerChip
                  label={t("Speech model")}
                  selectedId={model?.id ?? ""}
                  entries={models.map((entry) => ({
                    id: entry.id,
                    name: entry.name,
                    subtitle: modelSubtitle(entry),
                  }))}
                  onSelect={setModelId}
                />
                {voiceOptions.length > 0 ? (
                  <DockSelectChip
                    label={t("Voice")}
                    value={listedVoice}
                    options={voiceOptions.map((option) => option.value)}
                    onChange={setVoice}
                    format={voiceLabel}
                  />
                ) : null}
              </>
            }
          >
            {text.length > caps.inputLimit * 0.8 ? (
              <p className="stage-dock-hint studio-desk-variant">
                {`${Math.min(text.length, caps.inputLimit)} / ${caps.inputLimit}`}
              </p>
            ) : null}
          </DockComposer>
        </Dock>
      }
      inspector={inspector}
      strip={
        <Filmstrip
          kinds={["speech"]}
          epoch={galleryEpoch}
          pending={working ? 1 : 0}
          onArtifactsChanged={setNarrations}
          onOpenGallery={onOpenGallery}
          onReusePrompt={(artifact) => setText(artifact.prompt)}
        />
      }
    />
  );
}
