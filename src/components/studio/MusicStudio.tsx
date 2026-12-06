// Music on the desk (ADR-0111): async queue + poll, like video, with
// per-model input rules (lyrics required / optional / forbidden) and
// duration-bracket pricing. The logic lives in `useMusicCreation`; this file
// draws it.

import { t } from "../../lib/i18n";
import type { ReactNode } from "react";
import { modelSubtitle } from "../../lib/studio/model-subtitle";
import type { MediaCatalog } from "../../lib/studio/types";
import { Switch } from "../ui/Switch";
import { useMusicCreation } from "./create/useMusicCreation";
import { AudioScene } from "./desk/AudioScene";
import { Filmstrip } from "./desk/Filmstrip";
import { StudioDesk } from "./desk/StudioDesk";
import { JobFailureNotice } from "./JobFailureNotice";
import { SliderField, StudioField } from "./controls";
import { Dock, DockComposer } from "./stage/Dock";
import { ModelPickerChip } from "./stage/ModelPicker";

export function MusicStudio({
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
    lyrics,
    setLyrics,
    instrumental,
    setInstrumental,
    writeLyrics,
    setWriteLyrics,
    setDurationSeconds,
    galleryEpoch,
    tracks,
    setTracks,
    landed,
    reveal,
    setReveal,
    job,
    duration,
    instrumentalOn,
    writeLyricsOn,
    costCredits,
    lyricsMissing,
    busy,
    wait,
    canSubmit,
    start,
  } = useMusicCreation({ catalog });

  const inspector = (
    <>
      {caps.instrumental ? (
        <StudioField label={t("Instrumental")} hint={t("No vocals")}>
          <Switch
            checked={instrumental}
            onCheckedChange={setInstrumental}
            aria-label={t("Instrumental only")}
          />
        </StudioField>
      ) : null}
      {caps.lyricsOptimizer && !instrumentalOn ? (
        <StudioField label={t("Write the lyrics for me")} hint={t("From your prompt")}>
          <Switch
            checked={writeLyrics}
            onCheckedChange={setWriteLyrics}
            aria-label={t("Write the lyrics for me")}
          />
        </StudioField>
      ) : null}
      {caps.lyrics !== "none" && !instrumentalOn && !writeLyricsOn ? (
        <StudioField
          label={t("Lyrics")}
          hint={caps.lyrics === "required" ? t("Required for this model") : t("Optional")}
        >
          <textarea
            className="studio-textarea"
            rows={6}
            value={lyrics}
            maxLength={caps.lyricsLimit}
            placeholder={t("Verse 1: …\nChorus: …")}
            onChange={(event) => setLyrics(event.target.value)}
          />
        </StudioField>
      ) : null}
      {caps.durationSeconds && duration !== undefined ? (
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
            newest={tracks[0]}
            wait={wait}
            reveal={reveal}
            onRevealEnd={() => setReveal(false)}
            hint={t("Describe a track. It will play here.")}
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
            maxLength={caps.promptLimit}
            placeholder={t("Genre, mood, tempo, instruments")}
            ariaLabel={t("Prompt")}
            rewrite={{ kind: "musicPrompt", modelId: model?.id, modelName: model?.name }}
            cost={costCredits}
            canSend={canSubmit}
            busy={busy}
            onSend={start}
            sendLabel={t("Generate music")}
            blocker={
              lyricsMissing && prompt.trim()
                ? {
                    text: t("This model needs lyrics, or switch to instrumental."),
                    actions: caps.instrumental
                      ? [{ label: t("Instrumental"), onAction: () => setInstrumental(true) }]
                      : undefined,
                  }
                : undefined
            }
            tools={
              <ModelPickerChip
                label={t("Music model")}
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
          kinds={["music"]}
          epoch={galleryEpoch}
          pending={busy ? 1 : 0}
          onArtifactsChanged={setTracks}
          onOpenGallery={onOpenGallery}
          onReusePrompt={(artifact) => setPrompt(artifact.prompt)}
        />
      }
    />
  );
}
