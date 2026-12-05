// The speech desk's logic, without its screen: the model, the voice (listed,
// cloned or a provider id), the two rails (ADR-0076) and what landed.
// `SpeechStudio` draws it.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { t } from "../../../lib/i18n";
import { registerDownloadedArtifact, saveArtifactFromBase64 } from "../../../lib/studio/artifacts";
import { beginRenders } from "../../../lib/studio/media-jobs-live";
import { useCreationPlace } from "../../../lib/studio/creation-place";
import { useMediaJob } from "../../../lib/studio/async-job";
import { estimateCostCredits, speechModels } from "../../../lib/studio/catalog";
import { estimateRenderMs, renderEtaKey } from "../../../lib/studio/render-eta";
import {
  acceptedFormat,
  acceptedSpeed,
  acceptedVoice,
  defaultSpeechModel,
  estimatedSpeechSeconds,
  generateSpeech,
  insertTag,
  queuedSpeechJob,
  rememberedVoiceIds,
  rememberVoiceId,
  speechCapabilities,
  type SpeechFormat,
} from "../../../lib/studio/speech";
import type { MediaCatalog, StudioArtifact } from "../../../lib/studio/types";
import { useClonedVoices } from "../../../lib/studio/use-cloned-voices";
import { effectiveOption } from "../controls";
import { useJobWait } from "../desk/useJobWait";

export function useSpeechCreation({ catalog }: { catalog: MediaCatalog }) {
  const models = useMemo(() => speechModels(catalog), [catalog]);
  const [modelId, setModelId] = useState("");
  const model = models.find((entry) => entry.id === modelId) ?? defaultSpeechModel(models);
  const caps = useMemo(() => speechCapabilities(model), [model]);

  const [voice, setVoice] = useState("");
  const [voiceId, setVoiceId] = useState("");
  // Voices the person made from a sample, on the engine that clones (ADR-0077).
  const cloned = useClonedVoices(model?.id, caps.cloning !== undefined);
  const [voicesOpen, setVoicesOpen] = useState(false);
  const voiceOptions = [
    ...cloned.options,
    ...caps.voices.map((entry) => ({ value: entry, label: entry })),
  ];
  const listedVoice =
    effectiveOption(
      voiceOptions.map((option) => option.value),
      voice,
    ) ||
    caps.defaultVoice ||
    "";
  // A provider Voice ID, where the model takes one, wins over the list.
  const effectiveVoice = acceptedVoice(
    caps,
    caps.customVoiceId && voiceId.trim() ? voiceId : listedVoice,
  );

  const [text, setText] = useState("");
  const [speed, setSpeed] = useState<number | undefined>(undefined);
  const effectiveSpeed = acceptedSpeed(caps, speed);
  // The format the model answers in: the one chosen when it takes it, else
  // its own default (Chatterbox HD answers only wav).
  const [chosenFormat, setFormat] = useState<SpeechFormat | undefined>(undefined);
  const format = acceptedFormat(caps, chosenFormat);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [galleryEpoch, setGalleryEpoch] = useState(0);
  const [narrations, setNarrations] = useState<StudioArtifact[]>([]);
  const [landed, setLanded] = useState<{ path: string } | undefined>(undefined);
  const [reveal, setReveal] = useState(false);
  const land = useCallback((path: string) => {
    setLanded({ path });
    setReveal(true);
  }, []);
  const abortRef = useRef<AbortController | undefined>(undefined);
  const textRef = useRef<HTMLTextAreaElement>(null);
  const rememberedIds = useMemo(() => rememberedVoiceIds(), []);

  useEffect(() => () => abortRef.current?.abort(), []);
  // In a project's creation space, a narration is filed there.
  const creation = useCreationPlace();

  // The queue rail: Rust already wrote the file into the gallery directory.
  const job = useMediaJob("speech", (artifact, finished) => {
    registerDownloadedArtifact(artifact, {
      kind: "speech",
      model: finished.model,
      prompt: finished.prompt,
    });
    setGalleryEpoch((epoch) => epoch + 1);
    land(artifact.path);
  });
  const waiting =
    job.state.phase === "queueing" ||
    job.state.phase === "queued" ||
    job.state.phase === "processing"
      ? job.state
      : undefined;
  const working = busy || Boolean(waiting);
  const estimate = useMemo(() => estimateRenderMs(renderEtaKey("speech", model?.id)), [model?.id]);
  // The one-call rail has no job row; its wait starts when the request does.
  const [narratingSince, setNarratingSince] = useState<number | undefined>(undefined);
  useEffect(() => setNarratingSince(busy ? Date.now() : undefined), [busy]);
  const queuedWait = useJobWait(
    (model?.id ?? "") + text.slice(0, 64),
    waiting,
    estimate,
    t("Recording your voice-over"),
  );
  const wait =
    queuedWait ??
    (narratingSince !== undefined
      ? {
          seed: (model?.id ?? "") + text.slice(0, 64),
          phase: "processing" as const,
          startedAt: narratingSince,
          estimateMs: estimate,
          label: t("Narrating your text"),
        }
      : undefined);

  const input = text.trim().slice(0, caps.inputLimit);
  // No price before there is a text: "~0 credits" read as free.
  const costCredits =
    model && input
      ? estimateCostCredits(model, {
          characters: input.length,
          durationSeconds: estimatedSpeechSeconds(input.length),
          multiplier: catalog.priceMultiplier,
        })
      : undefined;
  const canSubmit = Boolean(model && input) && !working;

  const generate = useCallback(async () => {
    if (!model || !input || working) return;
    setError(null);
    if (caps.customVoiceId && voiceId.trim()) rememberVoiceId(voiceId);
    if (caps.rail === "queue") {
      void job.start(
        queuedSpeechJob(catalog, caps, {
          model,
          text: input,
          voice: effectiveVoice,
          speed: effectiveSpeed,
        }),
      );
      return;
    }
    const controller = new AbortController();
    abortRef.current = controller;
    setBusy(true);
    // Counted in the bar, and as a tile in a project's space, while it renders.
    const release = beginRenders(1, creation?.key);
    try {
      const { base64 } = await generateSpeech({
        model: model.id,
        input,
        voice: effectiveVoice,
        speed: effectiveSpeed,
        format,
        signal: controller.signal,
      });
      const saved = await saveArtifactFromBase64(base64, format, {
        kind: "speech",
        model: model.id,
        prompt: input,
      });
      await creation?.file(saved.id);
      setGalleryEpoch((epoch) => epoch + 1);
      land(saved.path);
    } catch (err) {
      if (!(err instanceof DOMException && err.name === "AbortError")) {
        setError(err instanceof Error ? err.message : t("The narration failed."));
      }
    } finally {
      release();
      setBusy(false);
    }
  }, [
    model,
    input,
    working,
    caps,
    voiceId,
    job,
    catalog,
    effectiveVoice,
    effectiveSpeed,
    format,
    land,
    creation,
  ]);

  const cancel = useCallback(() => abortRef.current?.abort(), []);

  const addTag = useCallback(
    (tag: string) => {
      const area = textRef.current;
      const at = area ? area.selectionStart : text.length;
      const next = insertTag(text, tag, at);
      setText(next.text.slice(0, caps.inputLimit));
      requestAnimationFrame(() => {
        area?.focus();
        area?.setSelectionRange(next.caret, next.caret);
      });
    },
    [text, caps.inputLimit],
  );

  return {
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
  };
}
