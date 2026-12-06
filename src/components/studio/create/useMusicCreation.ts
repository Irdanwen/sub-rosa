// The music desk's logic, without its screen: the model and its input rules
// (lyrics required, optional or forbidden), the duration bracket, the durable
// job and what landed. `MusicStudio` draws it.

import { useCallback, useMemo, useState } from "react";
import { t } from "../../../lib/i18n";
import { registerDownloadedArtifact } from "../../../lib/studio/artifacts";
import { useMediaJob } from "../../../lib/studio/async-job";
import {
  acceptedDuration,
  estimateCostCredits,
  musicCapabilities,
  musicModels,
  musicQueueBody,
  musicRequestMissing,
} from "../../../lib/studio/catalog";
import { musicPaths, retrieveBody } from "../../../lib/studio/paths";
import { estimateRenderMs, renderEtaKey } from "../../../lib/studio/render-eta";
import type { MediaCatalog, StudioArtifact } from "../../../lib/studio/types";
import { useJobWait } from "../desk/useJobWait";

// Carpe Diem streams the finished track as the retrieve body (one shot);
// Venice answers JSON with an `audio_url`. Both shapes must be accepted.
const AUDIO_URL_FIELDS = ["audio_url", "url"];

export function useMusicCreation({ catalog }: { catalog: MediaCatalog }) {
  const models = useMemo(() => musicModels(catalog), [catalog]);
  const paths = musicPaths(catalog.backend);
  const [modelId, setModelId] = useState(models[0]?.id ?? "");
  const model = models.find((entry) => entry.id === modelId);
  const caps = musicCapabilities(model ?? modelId);

  const [prompt, setPrompt] = useState("");
  const [lyrics, setLyrics] = useState("");
  const [instrumental, setInstrumental] = useState(false);
  const [writeLyrics, setWriteLyrics] = useState(false);
  const [durationSeconds, setDurationSeconds] = useState<number | undefined>(undefined);
  const [galleryEpoch, setGalleryEpoch] = useState(0);
  const [tracks, setTracks] = useState<StudioArtifact[]>([]);
  const [landed, setLanded] = useState<{ path: string } | undefined>(undefined);
  const [reveal, setReveal] = useState(false);

  // Rust already wrote the file into the gallery directory (it may have landed
  // while the app was closed); all that is left is indexing it.
  const job = useMediaJob("music", (artifact, finished) => {
    registerDownloadedArtifact(artifact, {
      kind: "music",
      model: finished.model,
      prompt: finished.prompt,
    });
    setGalleryEpoch((epoch) => epoch + 1);
    setLanded({ path: artifact.path });
    setReveal(true);
  });

  // Derived, never stored: a length picked on one model is snapped to what the
  // next one accepts, and an untouched slider opens on the model's default.
  const duration = acceptedDuration(caps, durationSeconds);
  const instrumentalOn = caps.instrumental && instrumental;
  const writeLyricsOn = caps.lyricsOptimizer === true && writeLyrics && !instrumentalOn;
  const costCredits = model
    ? estimateCostCredits(model, {
        durationSeconds: duration,
        multiplier: catalog.priceMultiplier,
      })
    : undefined;

  const lyricsMissing =
    musicRequestMissing(caps, {
      lyrics,
      instrumental: instrumentalOn,
      writeLyrics: writeLyricsOn,
    }) === "lyrics";
  const waiting =
    job.state.phase === "queueing" ||
    job.state.phase === "queued" ||
    job.state.phase === "processing"
      ? job.state
      : undefined;
  const busy = Boolean(waiting);
  const estimate = useMemo(() => estimateRenderMs(renderEtaKey("music", modelId)), [modelId]);
  const wait = useJobWait(modelId + prompt, waiting, estimate, t("Composing your track"));
  const canSubmit = Boolean(model && prompt.trim()) && !lyricsMissing && !busy;

  const start = useCallback(() => {
    if (!model || !prompt.trim()) return;
    const body = musicQueueBody(caps, {
      model: model.id,
      prompt,
      lyrics,
      instrumental: instrumentalOn,
      writeLyrics: writeLyricsOn,
      durationSeconds: duration,
    });
    void job.start({
      kind: "music",
      model: model.id,
      prompt: prompt.trim(),
      extension: "mp3",
      queuePath: paths.queue,
      queueBody: body,
      retrieve: (queueId) => ({
        path: paths.retrieve,
        body: retrieveBody(queueId, model.id),
      }),
      urlFields: AUDIO_URL_FIELDS,
    });
  }, [model, prompt, caps, instrumentalOn, writeLyricsOn, lyrics, duration, job, paths]);

  return {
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
    waiting,
    busy,
    wait,
    canSubmit,
    start,
  };
}
