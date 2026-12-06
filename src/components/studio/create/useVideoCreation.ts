// The video desk's logic, without its screen: the family and its direction,
// the frames and references, the handoff and the chain, consent, the quote and
// the durable queue (any number of renders at once). `VideoStudio` draws it.

import { t } from "../../../lib/i18n";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  artifactSrc,
  listArtifacts,
  readArtifactBase64,
  registerDownloadedArtifact,
} from "../../../lib/studio/artifacts";
import { useMediaJobQueue } from "../../../lib/studio/async-job";
import {
  isReferenceToVideoModel,
  variantFor,
  isSeedanceModel,
  isVideoUpscaleModel,
  requiresOpeningFrame,
  type VideoFamily,
  videoFamilies,
} from "../../../lib/studio/catalog";
import { mediaJson } from "../../../lib/studio/client";
import { inlineMediaInputs, videoRequestBody } from "../../../lib/studio/video-request";
import { hasSeedanceConsent } from "../../../lib/studio/consent";
import { imageSize } from "../../../lib/studio/downscale";
import {
  maxVideoReferences,
  seedanceImageProblem,
  seedancePersonMediaCaveat,
  seedancePromptAdvice,
  requestSizeProblem,
  takesReferenceAudio,
  takesReferenceClips,
} from "../../../lib/studio/seedance";
import {
  dataUriSeconds,
  mediaSeconds,
  type ReferenceMedia,
  referenceAudioProblem,
  referenceClipProblem,
} from "../../../lib/studio/reference-media";
import { anchorOf, chainCost, chainOf, isChained } from "../../../lib/studio/chain";
import {
  closestAspectRatio,
  continuationPrompt,
  extractFrameAt,
  extractHandoffFrame,
} from "../../../lib/studio/frames";
import { estimateRenderMs, renderEtaKey } from "../../../lib/studio/render-eta";
import {
  effectiveVideoConstraints,
  missingRequiredFields,
  rememberConstraintError,
} from "../../../lib/studio/model-constraints";
import {
  retrieveBody,
  supportsVideoQuote,
  VIDEO_QUEUE_PATH,
  VIDEO_QUOTE_PATH,
  VIDEO_RETRIEVE_PATH,
} from "../../../lib/studio/paths";
import { type VideoQuoteAnswer, videoQuoteCredits } from "../../../lib/studio/video-quote";
import type { MediaCatalog, MediaModel, StudioArtifact } from "../../../lib/studio/types";
import type { StageResult } from "../stage/Scene";
import { effectiveOption } from "../controls";

const VIDEO_URL_FIELDS = ["video_url", "url"];

type VideoSurface = "shot" | "video";

export interface Handoff {
  artifactId: string;
  fileName: string;
  src: string;
  timeSeconds: number;
  durationSeconds: number;
}

const ANCHOR_AT_FRACTION = 0.15;

const MAX_VIDEO_INPUT_BYTES = 15 * 1024 * 1024;

export function useVideoCreation({ catalog }: { catalog: MediaCatalog }) {
  const families = useMemo(() => videoFamilies(catalog), [catalog]);
  const availableSurfaces = useMemo<VideoSurface[]>(
    () =>
      (["shot", "video"] as const).filter((entry) =>
        families.some((family) =>
          entry === "video"
            ? family.videoModel
            : family.textModel || family.imageModel || family.referenceModel,
        ),
      ),
    [families],
  );
  const [surface, setSurface] = useState<VideoSurface>("shot");
  const effectiveSurface = availableSurfaces.includes(surface)
    ? surface
    : (availableSurfaces[0] ?? "shot");
  const familiesForSurface = useMemo(
    () =>
      families.filter((family) =>
        effectiveSurface === "video"
          ? family.videoModel
          : family.textModel || family.imageModel || family.referenceModel,
      ),
    [families, effectiveSurface],
  );
  const [familyKey, setFamilyKey] = useState("");
  const family =
    familiesForSurface.find((entry) => entry.key === familyKey) ?? familiesForSurface[0];
  // Comparison: extra families that render the same request in parallel; each
  // shows up as its own card in the job list.
  const [alsoKeys, setAlsoKeys] = useState<string[]>([]);
  const alsoFamilies = useMemo(
    () =>
      alsoKeys
        .filter((key) => key !== family?.key)
        .map((key) => familiesForSurface.find((entry) => entry.key === key))
        .filter((entry): entry is VideoFamily => Boolean(entry)),
    [alsoKeys, family, familiesForSurface],
  );

  const [prompt, setPrompt] = useState("");
  const [negativePrompt, setNegativePrompt] = useState("");
  const [duration, setDuration] = useState("");
  const [aspectRatio, setAspectRatio] = useState("");
  const [resolution, setResolution] = useState("");
  // Shot inputs, all optional and all combinable: an opening frame (with an
  // optional end frame - the pair is how transition models morph between two
  // stills) and style/subject reference photos.
  const [openingFrame, setOpeningFrame] = useState("");
  const [endFrame, setEndFrame] = useState("");
  const [references, setReferences] = useState<string[]>([]);
  /** Why the last reference photo was refused, if it was. */
  const [referenceError, setReferenceError] = useState<string | undefined>(undefined);
  /** Reference clips: what the seedance edit, extend and stitch workflows work
   * from. Each carries its gallery id (the bytes are read at submit) and its
   * length, which the quote needs to match what the queue bills. */
  const [referenceClips, setReferenceClips] = useState<ReferenceMedia[]>([]);
  /** Why the last clip was refused (too long, or the request got too big). */
  const [clipError, setClipError] = useState<string | undefined>(undefined);
  /** Reference audio: a timbre or a voice for the render to follow. Never sent
   * alone - the contract forbids it - so it rides with the photos or clips. */
  const [referenceAudio, setReferenceAudio] = useState<ReferenceMedia[]>([]);
  const [audioError, setAudioError] = useState<string | undefined>(undefined);
  // Which image slot the gallery picker is filling, if any. One picker serves
  // all three: they differ only in what they do with what comes back.
  const [picking, setPicking] = useState<
    "opening" | "end" | "reference" | "clip" | "audio" | undefined
  >(undefined);
  // Video direction: one source clip (upload or gallery) + the upscale factor
  // for the upscaler models.
  const [sourceVideo, setSourceVideo] = useState("");
  const [sourceVideoName, setSourceVideoName] = useState("");
  const [sourceVideoError, setSourceVideoError] = useState<string | undefined>(undefined);
  const [upscaleFactor, setUpscaleFactor] = useState<"1" | "2" | "4">("2");
  // Continuity: which clip is being read for a handoff frame, and where the
  // opening frame currently in the form came from.
  const [continuingId, setContinuingId] = useState<string | undefined>(undefined);
  const [handoff, setHandoff] = useState<Handoff | undefined>(undefined);
  // The handoff point the slider is asking for, which trails the extracted one
  // while a re-read is in flight.
  const [handoffTime, setHandoffTime] = useState(0);
  const [handoffError, setHandoffError] = useState<string | undefined>(undefined);
  const [handoffNote, setHandoffNote] = useState<string | undefined>(undefined);
  // The chain the next render joins, and the look it is anchored to: a frame
  // from its first shot, sent as a reference so a face does not drift over
  // four generations that each only ever saw their predecessor.
  const [anchorFrame, setAnchorFrame] = useState("");
  const [keepLook, setKeepLook] = useState(true);
  const [looping, setLooping] = useState(false);
  const [videoArtifacts, setVideoArtifacts] = useState<StudioArtifact[]>([]);
  const [galleryVideos, setGalleryVideos] = useState<StudioArtifact[]>([]);
  /** The free quote for the current form, in credits. */
  const [quote, setQuote] = useState<undefined | number>(undefined);
  /** The clip last made here, for the scene, and whether its wipe has played. */
  const [lastResult, setLastResult] = useState<StageResult | undefined>(undefined);
  const [reveal, setReveal] = useState(false);
  const [galleryEpoch, setGalleryEpoch] = useState(0);
  const openingInputRef = useRef<HTMLInputElement>(null);
  const endInputRef = useRef<HTMLInputElement>(null);
  const referenceInputRef = useRef<HTMLInputElement>(null);
  const videoInputRef = useRef<HTMLInputElement>(null);
  const audioInputRef = useRef<HTMLInputElement>(null);

  /**
   * The chain's anchor frame is one more reference photo, offered when a chain
   * is in progress and the family can take references at all.
   */
  const canAnchor = Boolean(effectiveSurface === "shot" && anchorFrame && family?.referenceModel);
  const anchoring = canAnchor && keepLook;
  /** Everything that goes out as `reference_image_urls`: the user's photos
   * first (they were chosen deliberately), the chain's anchor last. */
  const outgoingReferences = useMemo(
    () => (anchoring ? [...references, anchorFrame] : references),
    [references, anchoring, anchorFrame],
  );
  // The variant follows the inputs: photos mean reference-to-video (the only
  // one that also takes a starting frame), a frame alone means image-to-video,
  // neither means text-to-video.
  const model =
    effectiveSurface === "video"
      ? family?.videoModel
      : variantFor(family, {
          hasFrame: Boolean(openingFrame),
          // A reference clip resolves the variant just like a photo does:
          // edit, extend and stitch all live on reference-to-video.
          hasReferences: outgoingReferences.length > 0 || referenceClips.length > 0,
        });
  /** How many reference photos this family takes. Read off the reference
   * variant rather than the resolved one: the cap has to hold while the user
   * is still adding the first photo, when `model` is not the reference
   * variant yet. */
  const referenceCap = maxVideoReferences(family?.referenceModel ?? model);
  /** Whether this family's reference variant takes clips at all. Most do not:
   * the public `-basic` variants publish `video_input: false`. */
  const clipsAllowed = takesReferenceClips(family?.referenceModel);
  /** Reference audio lands the other way round: the public variants do take it. */
  const audioAllowed = takesReferenceAudio(family?.referenceModel);
  /** Seedance reference renders route from the prompt: a wrong opening or a
   * loose mention silently runs the wrong workflow (and bills for it), so the
   * advice sits under the prompt rather than in a failure message after. */
  const promptAdvice = seedancePromptAdvice(model, prompt);
  /** The public seedance variants refuse person-bearing media whatever is
   * attested, so the checkbox says what it actually buys. */
  const personMediaCaveat = seedancePersonMediaCaveat(model);
  // Bumped when a rejection teaches us something, so the pickers re-derive.
  const [constraintEpoch, setConstraintEpoch] = useState(0);
  const constraints = useMemo(
    () => effectiveVideoConstraints(model),
    // biome-ignore lint/correctness/useExhaustiveDependencies: the epoch is the
    // signal that learned constraints changed under us.
    [model, constraintEpoch],
  );

  // The chain on screen: the one being continued, else the most recent one in
  // the gallery (artifacts arrive newest first).
  const activeChain = useMemo(() => {
    const seed = handoff
      ? videoArtifacts.find((entry) => entry.id === handoff.artifactId)
      : videoArtifacts.find((entry) => isChained(entry, videoArtifacts));
    return seed ? chainOf(seed, videoArtifacts) : [];
  }, [handoff, videoArtifacts]);
  const chainSpend = useMemo(() => chainCost(activeChain), [activeChain]);

  const isUpscale = Boolean(model && isVideoUpscaleModel(model.id));

  // Seedance gates any clip built from a photo behind a face-media attestation,
  // remembered so it is asked once. A comparison render can target several
  // models at once, so any seedance target in a reference direction pulls it in.
  const [consent, setConsent] = useState(hasSeedanceConsent);
  /** Any media showing a person can drive the render, whether it opens it,
   * steers it, or is the clip being extended - so the attestation follows the
   * presence of face-bearing media, not a mode. */
  const buildsFromFaceMedia =
    Boolean(openingFrame) || outgoingReferences.length > 0 || referenceClips.length > 0;
  const consentTargets = useMemo(
    () =>
      [
        model,
        ...alsoFamilies.map((entry) =>
          effectiveSurface === "video"
            ? entry.videoModel
            : variantFor(entry, {
                hasFrame: Boolean(openingFrame),
                hasReferences: outgoingReferences.length > 0,
              }),
        ),
      ].filter((entry): entry is MediaModel => Boolean(entry)),
    [model, alsoFamilies, effectiveSurface, openingFrame, outgoingReferences.length],
  );
  const needsConsent =
    buildsFromFaceMedia && consentTargets.some((target) => isSeedanceModel(target.id));

  // Switching family can land on a reference variant that takes no clips. Clips
  // already picked would then be dropped by `videoRequestBody` at submit, after
  // the prompt had been written around them - so they are let go here, while the
  // slot they were in is still on screen.
  useEffect(() => {
    if (clipsAllowed) return;
    setReferenceClips((current) => (current.length > 0 ? [] : current));
    setClipError(undefined);
  }, [clipsAllowed]);

  // Same for the audio, which most families do not take either.
  useEffect(() => {
    if (audioAllowed) return;
    setReferenceAudio((current) => (current.length > 0 ? [] : current));
    setAudioError(undefined);
  }, [audioAllowed]);

  // The gallery's own clips are the natural v2v sources; refresh the list as
  // finished renders land.
  useEffect(() => {
    if (effectiveSurface !== "video") return;
    listArtifacts("video")
      .then(setGalleryVideos)
      .catch(() => undefined);
  }, [effectiveSurface, galleryEpoch]);

  const durationOptions = constraints?.durations ?? [];
  const aspectOptions = constraints?.aspect_ratios ?? [];
  const resolutionOptions = constraints?.resolutions ?? [];
  const effectiveDuration = effectiveOption(durationOptions, duration);
  const effectiveAspect = effectiveOption(aspectOptions, aspectRatio);
  const effectiveResolution = effectiveOption(resolutionOptions, resolution);

  // Rust downloaded the file into the gallery directory already (possibly
  // while the app was closed); the hook hydrates from the durable rows on
  // mount, so pending renders re-appear on their own.
  const queue = useMediaJobQueue("video", (artifact, finished) => {
    registerDownloadedArtifact(artifact, {
      kind: "video",
      model: finished.model,
      prompt: finished.prompt,
      // Rust carried the lineage on the row, so a render that landed while the
      // app was closed still joins its chain when it is indexed here.
      parentId: finished.parentArtifactId,
      parentHandoffSeconds: finished.parentHandoffSeconds,
      costCredits: finished.costCredits,
    });
    setGalleryEpoch((epoch) => epoch + 1);
    // The newest clip takes the scene, and wipes in once it can play.
    setLastResult({ kind: "video", src: artifactSrc({ path: artifact.path }) });
    setReveal(true);
  });
  /** How long each model in the queue has taken here before. Keyed off the
   * model list rather than the jobs: the entries are rebuilt every second by
   * the shared clock, and re-reading the store at 1 Hz for a number that
   * changes once per finished render is waste. */
  const queuedModels = queue.jobs.map((entry) => entry.job.model).join("|");
  const estimates = useMemo(() => {
    const known = new Map<string, number>();
    for (const model of queuedModels.split("|")) {
      if (!model || known.has(model)) continue;
      const estimate = estimateRenderMs(renderEtaKey("video", model));
      if (estimate !== undefined) known.set(model, estimate);
    }
    return known;
  }, [queuedModels]);

  // A rejected render carries the provider's own account of what the model
  // wanted. Read it once per job: the pickers then offer the right values, so
  // the second attempt is informed even for a model the catalog says nothing
  // about.
  const learnedJobs = useRef(new Set<string>());
  useEffect(() => {
    let learnedSomething = false;
    for (const entry of queue.jobs) {
      if (entry.phase !== "failed" || !entry.message) continue;
      if (learnedJobs.current.has(entry.job.id)) continue;
      learnedJobs.current.add(entry.job.id);
      if (Object.keys(rememberConstraintError(entry.job.model, entry.message)).length > 0) {
        learnedSomething = true;
      }
    }
    if (learnedSomething) setConstraintEpoch((epoch) => epoch + 1);
  }, [queue.jobs]);

  // Request body for any target model on the active surface. The shape lives
  // in `videoRequestBody` so both shells build the same one and it can be
  // tested without a component.
  const bodyForModel = useCallback(
    (target: MediaModel): Record<string, unknown> | undefined =>
      videoRequestBody({
        target,
        prompt,
        negativePrompt,
        openingFrame: effectiveSurface === "shot" ? openingFrame : undefined,
        endFrame: effectiveSurface === "shot" ? endFrame : undefined,
        references: effectiveSurface === "shot" ? outgoingReferences : undefined,
        // The chain's anchor is the look of the previous clip, a stage rather
        // than an identity: kling takes it as a scene image, after the
        // person's own photos have taken the elements.
        referenceRoles: anchoring
          ? [...references.map(() => undefined), { scene: true }]
          : undefined,
        referenceVideos:
          effectiveSurface === "shot" ? referenceClips.map((clip) => clip.dataUri) : undefined,
        referenceVideoSeconds:
          effectiveSurface === "shot" ? referenceClips.map((clip) => clip.seconds) : undefined,
        referenceAudio:
          effectiveSurface === "shot" ? referenceAudio.map((track) => track.dataUri) : undefined,
        sourceVideo: effectiveSurface === "video" ? sourceVideo : undefined,
        upscaleFactor: Number(upscaleFactor),
        duration,
        aspectRatio,
        resolution,
        consent,
      }),
    [
      prompt,
      negativePrompt,
      effectiveSurface,
      openingFrame,
      endFrame,
      outgoingReferences,
      anchoring,
      references,
      referenceClips,
      referenceAudio,
      sourceVideo,
      upscaleFactor,
      duration,
      aspectRatio,
      resolution,
      consent,
    ],
  );

  const queueBody = useCallback(
    (): Record<string, unknown> | undefined => (model ? bodyForModel(model) : undefined),
    [model, bodyForModel],
  );

  // Free price check, refreshed as the form changes (skipped for families
  // whose quote endpoint rejects valid payloads).
  useEffect(() => {
    setQuote(undefined);
    const body = queueBody();
    if (!body || !model || !supportsVideoQuote(model.id)) return;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      mediaJson<VideoQuoteAnswer>(VIDEO_QUOTE_PATH, body)
        .then((response) => {
          // In credits, as the operator charges them (video-quote.ts).
          const credits = videoQuoteCredits(response, catalog.priceMultiplier ?? 1);
          if (!cancelled && credits !== undefined) setQuote(credits);
        })
        .catch(() => undefined);
    }, 600);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [queueBody, model, catalog.priceMultiplier]);

  const start = useCallback(() => {
    if (!model) return;
    const targets = [
      model,
      ...alsoFamilies.map((entry) =>
        effectiveSurface === "video"
          ? entry.videoModel
          : variantFor(entry, {
              hasFrame: Boolean(openingFrame),
              hasReferences: outgoingReferences.length > 0,
            }),
      ),
    ].filter((entry): entry is MediaModel => Boolean(entry));
    for (const target of targets) {
      const body = bodyForModel(target);
      if (!body) continue;
      void queue.start({
        kind: "video",
        model: target.id,
        prompt: prompt.trim(),
        extension: "mp4",
        queuePath: VIDEO_QUEUE_PATH,
        queueBody: body,
        parentArtifactId: handoff?.artifactId,
        parentHandoffSeconds: handoff?.timeSeconds,
        costCredits: quote,
        retrieve: (queueId) => ({
          path: VIDEO_RETRIEVE_PATH,
          body: retrieveBody(queueId, target.id),
        }),
        urlFields: VIDEO_URL_FIELDS,
      });
    }
  }, [
    model,
    alsoFamilies,
    effectiveSurface,
    openingFrame,
    outgoingReferences.length,
    bodyForModel,
    prompt,
    queue,
    handoff,
    quote,
    catalog.priceMultiplier,
  ]);

  /**
   * Add a reference clip: measure it, check it against what this version
   * documents, and only then keep it. Every one of those limits is reported by
   * the provider *after* a render is queued and billed, so they are checked
   * here instead - and in `reference-media`, so the phone checks the same ones.
   */
  const addReferenceClip = useCallback(
    async (dataUri: string, artifact: StudioArtifact) => {
      setClipError(undefined);
      const candidate: ReferenceMedia = {
        id: artifact.id,
        label: artifact.prompt || artifact.fileName,
        dataUri,
        seconds: await mediaSeconds(artifactSrc(artifact), "video"),
      };
      const problem = referenceClipProblem(family?.referenceModel, referenceClips, candidate);
      if (problem) {
        setClipError(problem);
        return;
      }
      setReferenceClips((current) => [...current, candidate]);
    },
    [referenceClips, family?.referenceModel],
  );

  /** Add a reference audio track, off the device. The gallery's own music and
   * speech are offered too, through the same picker as the clips. */
  const addReferenceAudio = useCallback(
    async (dataUri: string, entry: { id: string; label: string }) => {
      setAudioError(undefined);
      const candidate: ReferenceMedia = {
        ...entry,
        dataUri,
        seconds: await dataUriSeconds(dataUri, "audio"),
      };
      const problem = referenceAudioProblem(referenceAudio, candidate);
      if (problem) {
        setAudioError(problem);
        return;
      }
      setReferenceAudio((current) => [...current, candidate]);
    },
    [referenceAudio],
  );

  /** Add a reference photo, refusing the shapes the model is known to reject
   * before the render is queued rather than after it has been billed. */
  const addReference = useCallback(
    async (dataUri: string) => {
      setReferenceError(undefined);
      const problem = seedanceImageProblem(family?.referenceModel, await imageSize(dataUri));
      if (problem) {
        setReferenceError(problem);
        return;
      }
      setReferences((current) => [...current, dataUri].slice(0, referenceCap));
    },
    [family?.referenceModel, referenceCap],
  );

  const readInto = useCallback((file: File | undefined, set: (dataUri: string) => void) => {
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") set(reader.result);
    };
    reader.readAsDataURL(file);
  }, []);

  const onPickVideoFile = useCallback(
    (file: File | undefined) => {
      if (!file) return;
      setSourceVideoError(undefined);
      if (file.size > MAX_VIDEO_INPUT_BYTES) {
        setSourceVideoError("That clip is too large. Keep the source under 15 MB.");
        return;
      }
      readInto(file, (dataUri) => {
        setSourceVideo(dataUri);
        setSourceVideoName(file.name);
      });
    },
    [readInto],
  );

  const pickGalleryVideo = useCallback(async (artifact: StudioArtifact) => {
    setSourceVideoError(undefined);
    if (artifact.bytes > MAX_VIDEO_INPUT_BYTES) {
      setSourceVideoError("That clip is too large. Keep the source under 15 MB.");
      return;
    }
    try {
      const base64 = await readArtifactBase64(artifact);
      setSourceVideo(`data:video/mp4;base64,${base64}`);
      setSourceVideoName(artifact.fileName);
    } catch {
      setSourceVideoError("Couldn't read that clip from the gallery.");
    }
  }, []);

  /**
   * Start the next shot where this clip ended: its handoff frame becomes the
   * opening frame, its prompt becomes the continuity prompt, and the family it
   * was rendered with is reselected when it can animate a frame.
   */
  const continueFrom = useCallback(
    async (artifact: StudioArtifact) => {
      const src = artifactSrc(artifact);
      setContinuingId(artifact.id);
      setHandoffError(undefined);
      setHandoffNote(undefined);
      try {
        const frame = await extractHandoffFrame(src);
        const source = families.find((entry) =>
          [entry.textModel, entry.imageModel, entry.referenceModel, entry.videoModel].some(
            (candidate) => candidate?.id === artifact.model,
          ),
        );
        setSurface("shot");
        if (source?.imageModel || source?.referenceModel) {
          setFamilyKey(source.key);
        } else if (source) {
          // Silently falling back to another family is how you end up wondering
          // why the continuation does not look like the shot it continues.
          setHandoffNote(
            t("{model} cannot start from an image. Pick the model to continue with.", {
              model: source.name,
            }),
          );
          setFamilyKey("");
        }
        setOpeningFrame(frame.dataUrl);
        setEndFrame("");
        setPrompt((current) => continuationPrompt(artifact.prompt || current));
        // Match the clip's own shape, or the next shot silently changes format.
        const ratio = closestAspectRatio(frame.width / Math.max(1, frame.height), aspectOptions);
        if (ratio) setAspectRatio(ratio);
        setHandoff({
          artifactId: artifact.id,
          fileName: artifact.fileName,
          src,
          timeSeconds: frame.timeSeconds,
          durationSeconds: frame.durationSeconds,
        });
        setHandoffTime(frame.timeSeconds);
        // The chain this render will join, and a frame from its first shot to
        // anchor the look on. Taken early in that shot (not at its handoff
        // point) so it shows the subject established, not mid-transition.
        const joined = chainOf(artifact, videoArtifacts);
        const first = anchorOf(joined) ?? artifact;
        const anchorSrc = first.id === artifact.id ? src : artifactSrc(first);
        extractFrameAt(anchorSrc, ANCHOR_AT_FRACTION * frame.durationSeconds)
          .then((anchor) => setAnchorFrame(anchor.dataUrl))
          // Anchoring is an improvement, never a requirement: without it the
          // chain still renders, it just drifts more.
          .catch(() => setAnchorFrame(""));
      } catch {
        setHandoffError("Couldn't read a frame from that clip.");
      } finally {
        setContinuingId(undefined);
      }
    },
    [families, aspectOptions],
  );

  // Dragging the handoff point re-reads that frame. Debounced: a drag fires a
  // stream of values and each read costs a seek plus a full-size encode.
  useEffect(() => {
    if (!handoff || Math.abs(handoffTime - handoff.timeSeconds) < 0.01) return;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      extractFrameAt(handoff.src, handoffTime)
        .then((frame) => {
          if (cancelled) return;
          setOpeningFrame(frame.dataUrl);
          setHandoff((current) =>
            current && current.artifactId === handoff.artifactId
              ? { ...current, timeSeconds: frame.timeSeconds }
              : current,
          );
        })
        .catch(() => {
          if (!cancelled) setHandoffError("Couldn't read that frame.");
        });
    }, 220);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [handoff, handoffTime]);

  /**
   * Close the loop: end this shot on the frame the chain opened with, so the
   * sequence can play round. Only the models that accept an end frame honour
   * it - the same bet the End frame field already makes.
   */
  const closeLoop = useCallback(
    async (next: boolean) => {
      setLooping(next);
      const first = activeChain[0];
      if (!next || !first) {
        setEndFrame("");
        return;
      }
      try {
        const frame = await extractFrameAt(artifactSrc(first), 0);
        setEndFrame(frame.dataUrl);
      } catch {
        setLooping(false);
        setHandoffError("Couldn't read the first shot's opening frame.");
      }
    },
    [activeChain],
  );

  const quoteCredits = quote;
  // Anything a provider has already refused this model for. Only fields it
  // complained about explicitly, so this can never block a valid render.
  const missingFields = useMemo(() => {
    const body = queueBody();
    return model && body ? missingRequiredFields(model.id, body) : [];
    // biome-ignore lint/correctness/useExhaustiveDependencies: the epoch tracks
    // what the last rejection taught us.
  }, [model, queueBody, constraintEpoch]);
  /** Whether everything together still fits in one request. Each input can be
   * within its own limit and the body still be over the shared cap, and the
   * backend only says so with a 413 once the render has been queued. */
  const oversize = useMemo(() => {
    const body = queueBody();
    return body ? requestSizeProblem(inlineMediaInputs(body)) : undefined;
  }, [queueBody]);
  const canSubmit =
    Boolean(queueBody()) && (!needsConsent || consent) && missingFields.length === 0 && !oversize;
  /** This variant wants the frame the clip starts from, on top of the photos.
   * The body refuses to build without it, so the button is already disabled;
   * this is what says why. */
  const needsOpeningFrame = Boolean(
    effectiveSurface === "shot" && requiresOpeningFrame(model?.id) && !openingFrame,
  );
  /** Photos were supplied but the resolved variant cannot carry them. */
  const droppedReferences = Boolean(
    effectiveSurface === "shot" &&
      outgoingReferences.length > 0 &&
      model &&
      !isReferenceToVideoModel(model.id),
  );

  // The scene: the render on its way (the newest one still running), else
  // the last clip made here, else the frame the next one opens on.
  const running = queue.jobs.filter((entry) => entry.phase !== "failed");
  const failed = queue.jobs.filter((entry) => entry.phase === "failed");
  const onScene = running[0];
  const sceneWait = onScene
    ? {
        seed: onScene.job.id + onScene.job.prompt,
        phase: onScene.phase === "failed" ? ("processing" as const) : onScene.phase,
        startedAt: Date.now() - onScene.elapsedMs,
        estimateMs: estimates.get(onScene.job.model),
      }
    : undefined;
  const sceneResult: StageResult | undefined =
    lastResult ??
    (effectiveSurface === "shot" && openingFrame
      ? { kind: "image", src: openingFrame, alt: t("Opening frame") }
      : undefined);

  return {
    availableSurfaces,
    setSurface,
    effectiveSurface,
    familiesForSurface,
    setFamilyKey,
    family,
    alsoKeys,
    setAlsoKeys,
    alsoFamilies,
    prompt,
    setPrompt,
    negativePrompt,
    setNegativePrompt,
    duration,
    setDuration,
    setAspectRatio,
    setResolution,
    openingFrame,
    setOpeningFrame,
    endFrame,
    setEndFrame,
    references,
    setReferences,
    referenceError,
    referenceClips,
    setReferenceClips,
    clipError,
    referenceAudio,
    setReferenceAudio,
    audioError,
    picking,
    setPicking,
    sourceVideo,
    sourceVideoName,
    sourceVideoError,
    upscaleFactor,
    setUpscaleFactor,
    continuingId,
    handoff,
    setHandoff,
    handoffTime,
    setHandoffTime,
    handoffError,
    handoffNote,
    keepLook,
    setKeepLook,
    looping,
    videoArtifacts,
    setVideoArtifacts,
    galleryVideos,
    reveal,
    setReveal,
    galleryEpoch,
    openingInputRef,
    endInputRef,
    referenceInputRef,
    videoInputRef,
    audioInputRef,
    canAnchor,
    model,
    referenceCap,
    clipsAllowed,
    audioAllowed,
    promptAdvice,
    personMediaCaveat,
    activeChain,
    chainSpend,
    isUpscale,
    consent,
    setConsent,
    needsConsent,
    durationOptions,
    aspectOptions,
    resolutionOptions,
    effectiveDuration,
    effectiveAspect,
    effectiveResolution,
    queue,
    start,
    addReferenceClip,
    addReferenceAudio,
    addReference,
    readInto,
    onPickVideoFile,
    pickGalleryVideo,
    continueFrom,
    closeLoop,
    quoteCredits,
    missingFields,
    oversize,
    canSubmit,
    needsOpeningFrame,
    droppedReferences,
    running,
    failed,
    onScene,
    sceneWait,
    sceneResult,
  };
}
