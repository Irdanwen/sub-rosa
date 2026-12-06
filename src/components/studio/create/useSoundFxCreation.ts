// The sound effects desk's logic, without its screen: the model, the
// duration rules, the durable job and what landed. `SoundFxStudio` draws it.

import { useCallback, useMemo, useState } from "react";
import { t } from "../../../lib/i18n";
import { registerDownloadedArtifact } from "../../../lib/studio/artifacts";
import { useMediaJob } from "../../../lib/studio/async-job";
import {
  acceptedDuration,
  estimateCostCredits,
  musicCapabilities,
  musicQueueBody,
  soundEffectsModels,
} from "../../../lib/studio/catalog";
import { musicPaths, retrieveBody } from "../../../lib/studio/paths";
import { estimateRenderMs, renderEtaKey } from "../../../lib/studio/render-eta";
import type { MediaCatalog, StudioArtifact } from "../../../lib/studio/types";
import { useJobWait } from "../desk/useJobWait";

/** Effects are described in a line, not a paragraph - and some backends cut
 * long descriptions anyway. */
export const SFX_PROMPT_LIMIT = 250;

const AUDIO_URL_FIELDS = ["audio_url", "url"];

export function useSoundFxCreation({ catalog }: { catalog: MediaCatalog }) {
  const models = useMemo(() => soundEffectsModels(catalog), [catalog]);
  const paths = musicPaths(catalog.backend);
  const [modelId, setModelId] = useState(models[0]?.id ?? "");
  const model = models.find((entry) => entry.id === modelId) ?? models[0];
  const caps = musicCapabilities(model);

  const [prompt, setPrompt] = useState("");
  // Auto duration lets the model size the effect to the description; the
  // slider only appears (and is only sent) when the user takes over.
  const [autoDuration, setAutoDuration] = useState(true);
  const [durationSeconds, setDurationSeconds] = useState(5);
  const [loop, setLoop] = useState(false);
  const [galleryEpoch, setGalleryEpoch] = useState(0);
  const [effects, setEffects] = useState<StudioArtifact[]>([]);
  const [landed, setLanded] = useState<{ path: string } | undefined>(undefined);
  const [reveal, setReveal] = useState(false);

  // The file is already in the gallery directory (Rust downloaded it, possibly
  // while the app was closed); indexing it is all that is left.
  const job = useMediaJob("sfx", (artifact, finished) => {
    registerDownloadedArtifact(artifact, {
      kind: "sfx",
      model: finished.model,
      prompt: finished.prompt,
    });
    setGalleryEpoch((epoch) => epoch + 1);
    setLanded({ path: artifact.path });
    setReveal(true);
  });

  const duration = acceptedDuration(caps, durationSeconds) ?? durationSeconds;
  const loopOn = caps.loop === true && loop;
  const costCredits = model
    ? estimateCostCredits(model, {
        durationSeconds: autoDuration ? undefined : duration,
        multiplier: catalog.priceMultiplier,
      })
    : undefined;

  const waiting =
    job.state.phase === "queueing" ||
    job.state.phase === "queued" ||
    job.state.phase === "processing"
      ? job.state
      : undefined;
  const busy = Boolean(waiting);
  const estimate = useMemo(() => estimateRenderMs(renderEtaKey("sfx", modelId)), [modelId]);
  const wait = useJobWait(modelId + prompt, waiting, estimate, t("Rendering your effect"));
  const canSubmit = Boolean(model && prompt.trim()) && !busy;

  const start = useCallback(() => {
    if (!model || !prompt.trim()) return;
    const body = musicQueueBody(caps, {
      model: model.id,
      prompt: prompt.trim().slice(0, SFX_PROMPT_LIMIT),
      durationSeconds: duration,
      autoDuration,
      loop: loopOn,
    });
    void job.start({
      kind: "sfx",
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
  }, [model, caps, prompt, autoDuration, duration, loopOn, job, paths]);

  return {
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
  };
}
