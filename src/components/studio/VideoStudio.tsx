// Video studio: model families group the text-to-video, image-to-video, and
// reference-to-video variants behind one picker with a direction toggle.
// Generation is always async (quote → queue → poll → download) and any number
// of renders can run at once. Rust owns the poll and the download once a job
// is queued, so a render survives the app being closed and lands in the
// gallery on its own — the job list here is a view of those durable rows. The
// logic lives in `useVideoCreation`; this file draws it.

import { t } from "../../lib/i18n";
import { ErrorMessage } from "../ui/ErrorMessage";
import { formatCredits, variantHint, isSeedanceModel } from "../../lib/studio/catalog";
import { rememberSeedanceConsent } from "../../lib/studio/consent";
import {
  maxReferenceAudio,
  maxReferenceVideos,
  referenceMention,
  seedanceWorkflowsFor,
} from "../../lib/studio/seedance";
import { takesKlingReferences } from "../../lib/studio/kling";
import { alternativeCount, type ChainShot, chainCuts } from "../../lib/studio/chain";
import { HANDOFF_ADJUST_WINDOW_SECONDS } from "../../lib/studio/frames";
import { describeJobFailure } from "../../lib/studio/job-errors";
import { explainConstraintError } from "../../lib/studio/model-constraints";
import type { ArtifactKind, MediaCatalog } from "../../lib/studio/types";
import { Select } from "../ui/Select";
import { MediaModelPicker, videoFamilyOption } from "./MediaModelPicker";
import { withInvariant } from "../../lib/studio/bible";
import { GalleryPicker } from "./GalleryPicker";
import { Filmstrip } from "./desk/Filmstrip";
import { DeskTools, StudioDesk } from "./desk/StudioDesk";
import { Dock, DockComposer, type DockBlocker } from "./stage/Dock";
import { DockSelectChip } from "./stage/DockChip";
import { ModelPickerChip } from "./stage/ModelPicker";
import { StageScene } from "./stage/Scene";
import { videoDirectionFilters, videoFamilyEntry } from "../../lib/studio/video-family-entries";
import { formatSeconds, PillGroup, SliderField, StudioField } from "./controls";
import { useVideoCreation } from "./create/useVideoCreation";
import { useEffect, useRef } from "react";
import { listArtifacts } from "../../lib/studio/artifacts";
import { STUDIO_MEDIA_CHANGED_EVENT, useCreationPlace } from "../../lib/studio/creation-place";
import { videoWorkflowOptions, type WorkflowStep } from "./create/video-workflow";
import { WorkflowMenu } from "./create/WorkflowMenu";

function formatResolution(option: string) {
  return option.toUpperCase();
}

const CLIP_KINDS: ArtifactKind[] = ["video"];

const AUDIO_KINDS: ArtifactKind[] = ["music", "speech", "sfx"];

export function VideoStudio({
  catalog,
  onAssembleChain,
  onOpenGallery,
}: {
  catalog: MediaCatalog;
  /** Hand a finished chain to the montage, trims already applied. */
  onAssembleChain?: (cuts: ChainShot[]) => void;
  onOpenGallery?: () => void;
}) {
  const {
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
  } = useVideoCreation({ catalog });

  // In a project's creation space, the ways to make a clip sit in one
  // Workflow menu; each one opens the field it needs.
  const creation = useCreationPlace();
  const alsoField = useRef<HTMLDivElement>(null);
  // The filmstrip is what lists the clips on the desk; the panel has none, so
  // it reads them itself, again whenever the space's media changes.
  useEffect(() => {
    if (!creation) return;
    let live = true;
    const load = () => {
      listArtifacts("video")
        .then((clips) => {
          if (live) setVideoArtifacts(clips.filter((clip) => clip.kind === "video"));
        })
        .catch(() => undefined);
    };
    load();
    window.addEventListener(STUDIO_MEDIA_CHANGED_EVENT, load);
    return () => {
      live = false;
      window.removeEventListener(STUDIO_MEDIA_CHANGED_EVENT, load);
    };
  }, [creation, setVideoArtifacts]);
  const newestClip = videoArtifacts.reduce<(typeof videoArtifacts)[number] | undefined>(
    (newest, entry) => (!newest || entry.createdAt > newest.createdAt ? entry : newest),
    undefined,
  );
  const workflowOptions = videoWorkflowOptions({
    family,
    familiesOffered: familiesForSurface.length,
    editsClips: availableSurfaces.includes("video"),
    hasClip: Boolean(newestClip),
  });
  const chooseWorkflow = (step: WorkflowStep) => {
    if (step === "edit") {
      setSurface("video");
      setFamilyKey("");
      return;
    }
    setSurface("shot");
    if (step === "reference") setPicking("reference");
    else if (step === "keyframe") setPicking("opening");
    else if (step === "extend" && newestClip) void continueFrom(newestClip);
    else if (step === "takes") {
      alsoField.current?.scrollIntoView({ block: "nearest" });
      alsoField.current?.querySelector<HTMLElement>("button, input, select")?.focus();
    }
  };

  const inspector = (
    <>
      {familiesForSurface.length > 1 ? (
        <div ref={alsoField} className="studio-create-field">
          <StudioField
            label={t("Also render with")}
            hint={
              alsoFamilies.length > 0
                ? t("{count} renders", { count: alsoFamilies.length + 1 })
                : t("Optional")
            }
          >
            <div className="studio-upload">
              {alsoFamilies.length > 0 ? (
                <div className="studio-compare-chips">
                  {alsoFamilies.map((entry) => (
                    <button
                      key={entry.key}
                      type="button"
                      className="studio-compare-chip"
                      aria-label={t("Stop rendering with {model}", { model: entry.name })}
                      onClick={() =>
                        setAlsoKeys((current) => current.filter((key) => key !== entry.key))
                      }
                    >
                      <span>{entry.name}</span>
                      <span aria-hidden>x</span>
                    </button>
                  ))}
                </div>
              ) : null}
              <MediaModelPicker
                value={null}
                placeholder={t("Add a model")}
                ariaLabel={t("Add a model to render with")}
                onChange={(key) =>
                  setAlsoKeys((current) => (current.includes(key) ? current : [...current, key]))
                }
                options={familiesForSurface
                  .filter((entry) => entry.key !== family?.key && !alsoKeys.includes(entry.key))
                  .map(videoFamilyOption)}
              />
            </div>
          </StudioField>
        </div>
      ) : null}
      {effectiveSurface === "shot" ? (
        <>
          <StudioField
            label={t("Opening frame")}
            hint={
              handoff
                ? t("Continuing at {position} of {duration}", {
                    position: formatSeconds(handoff.timeSeconds),
                    duration: formatSeconds(handoff.durationSeconds),
                  })
                : undefined
            }
          >
            <div className="studio-upload">
              {openingFrame ? (
                <img
                  src={openingFrame}
                  alt={t("Opening frame")}
                  className="studio-upload-preview"
                />
              ) : null}
              {handoff ? (
                <p className="studio-field-note">
                  {t("Handed off from {fileName}", { fileName: handoff.fileName })}
                </p>
              ) : null}
              {handoffNote ? <p className="studio-field-note">{handoffNote}</p> : null}
              {handoffError ? <ErrorMessage>{handoffError}</ErrorMessage> : null}
              <div className="studio-upload-actions">
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={() => {
                    setHandoff(undefined);
                    openingInputRef.current?.click();
                  }}
                >
                  {openingFrame ? t("Replace image") : t("Choose an image")}
                </button>
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={() => setPicking("opening")}
                >
                  {t("From the gallery")}
                </button>
              </div>
              <input
                ref={openingInputRef}
                type="file"
                accept="image/png,image/jpeg,image/webp"
                hidden
                onChange={(event) => {
                  readInto(event.target.files?.[0], setOpeningFrame);
                  event.target.value = "";
                }}
              />
            </div>
          </StudioField>
          {canAnchor ? (
            <label className="studio-consent">
              <input
                type="checkbox"
                checked={keepLook}
                onChange={(event) => setKeepLook(event.currentTarget.checked)}
              />
              <span>
                {t("Keep the first shot's look")}
                <span className="studio-consent-meta">
                  {t(
                    "Renders with {model} so a frame from the first shot can hold the subject and lighting steady down the chain.",
                    { model: family?.referenceModel?.name ?? t("the reference model") },
                  )}
                </span>
              </span>
            </label>
          ) : null}
          {handoff ? (
            <SliderField
              label={t("Handoff point")}
              min={Math.max(0, handoff.durationSeconds - HANDOFF_ADJUST_WINDOW_SECONDS)}
              max={handoff.durationSeconds}
              step={0.05}
              value={handoffTime}
              format={formatSeconds}
              onChange={setHandoffTime}
            />
          ) : null}
          {activeChain.length > 1 ? (
            <label className="studio-consent">
              <input
                type="checkbox"
                checked={looping}
                onChange={(event) => void closeLoop(event.currentTarget.checked)}
              />
              <span>
                {t("Close the loop")}
                <span className="studio-consent-meta">
                  {t(
                    "Ends this shot on the frame the chain opened with, so the sequence plays round.",
                  )}
                </span>
              </span>
            </label>
          ) : null}
          <StudioField label={t("End frame")} hint={t("Optional")}>
            <div className="studio-upload">
              {endFrame ? (
                <img src={endFrame} alt={t("End frame")} className="studio-upload-preview" />
              ) : null}
              <div className="studio-upload-actions">
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={() => endInputRef.current?.click()}
                >
                  {endFrame ? t("Replace image") : t("Add an end frame")}
                </button>
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={() => setPicking("end")}
                >
                  {t("From the gallery")}
                </button>
                {endFrame ? (
                  <button
                    type="button"
                    className="btn btn-secondary"
                    onClick={() => setEndFrame("")}
                  >
                    {t("Remove")}
                  </button>
                ) : null}
              </div>
              <input
                ref={endInputRef}
                type="file"
                accept="image/png,image/jpeg,image/webp"
                hidden
                onChange={(event) => {
                  readInto(event.target.files?.[0], setEndFrame);
                  event.target.value = "";
                }}
              />
            </div>
          </StudioField>
        </>
      ) : null}
      {effectiveSurface === "shot" && family?.referenceModel ? (
        <StudioField label={t("Reference photos")} hint={`${references.length} / ${referenceCap}`}>
          <div className="studio-upload">
            {references.length > 0 ? (
              <div className="studio-edit-sources">
                {references.map((reference, index) => (
                  <div key={`${index}-${reference.slice(-24)}`} className="studio-edit-source">
                    <img src={reference} alt={t("Reference {count}", { count: index + 1 })} />
                    {references.length > 1 || takesKlingReferences(family?.referenceModel) ? (
                      // The label is the name the prompt must use, so a
                      // seedance render reads "<Image 2>" here rather than a
                      // count the model would not recognise, and a kling one
                      // "@Element1" even when it is the only photo.
                      <span className="studio-edit-source-index">
                        {referenceMention(family?.referenceModel, "image", index + 1)}
                      </span>
                    ) : null}
                    <button
                      type="button"
                      className="studio-edit-source-remove"
                      aria-label={t("Remove reference {count}", { count: index + 1 })}
                      onClick={() =>
                        setReferences((current) => current.filter((_, i) => i !== index))
                      }
                    >
                      <span aria-hidden>x</span>
                    </button>
                  </div>
                ))}
              </div>
            ) : null}
            {references.length > 0 && family.referenceModel
              ? (() => {
                  // Seedance routes its workflow from the prompt and only
                  // recognises its own mention syntax, so how to name these
                  // photos is part of the input, not a nicety.
                  const mentions = references.map((_, index) =>
                    referenceMention(family.referenceModel, "image", index + 1),
                  );
                  const recipe = seedanceWorkflowsFor(family.referenceModel).find(
                    (entry) => entry.id === "reference",
                  );
                  // Kling reads its photos as elements and scene images, each
                  // with its own tag, so the tags are worth saying too.
                  if (takesKlingReferences(family.referenceModel)) {
                    return (
                      <p className="studio-hint">
                        {t(
                          "These photos steer style and subject. Name them in the prompt as {mentions}.",
                          { mentions: mentions.join(", ") },
                        )}
                      </p>
                    );
                  }
                  if (!isSeedanceModel(family.referenceModel.id)) return null;
                  return (
                    <>
                      <p className="studio-hint">
                        {t(
                          "Name them in the prompt as {mentions}, and start it with what you want done:",
                          {
                            mentions: mentions.join(", "),
                          },
                        )}
                      </p>
                      {/* Describing the opening was not enough: a prompt that
                          does not carry it verbatim routes to another workflow,
                          renders, and bills. So the button writes it. */}
                      {recipe ? (
                        <div className="studio-upload-actions">
                          <button
                            type="button"
                            className="btn btn-secondary"
                            title={recipe.description}
                            onClick={() =>
                              setPrompt((current) =>
                                current.startsWith(recipe.prefix) ? current : recipe.prefix,
                              )
                            }
                          >
                            {recipe.label}
                          </button>
                        </div>
                      ) : null}
                    </>
                  );
                })()
              : null}
            {referenceError ? <ErrorMessage>{referenceError}</ErrorMessage> : null}
            {references.length < referenceCap ? (
              <div className="studio-upload-actions">
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={() => referenceInputRef.current?.click()}
                >
                  {references.length > 0 ? t("Add another photo") : t("Choose a photo")}
                </button>
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={() => setPicking("reference")}
                >
                  {t("From the gallery")}
                </button>
              </div>
            ) : null}
            <input
              ref={referenceInputRef}
              type="file"
              accept="image/png,image/jpeg,image/webp"
              hidden
              onChange={(event) => {
                readInto(event.target.files?.[0], (dataUri) => void addReference(dataUri));
                event.target.value = "";
              }}
            />
          </div>
        </StudioField>
      ) : null}
      {effectiveSurface === "shot" && clipsAllowed ? (
        <StudioField
          label={t("Reference clips")}
          hint={`${referenceClips.length} / ${maxReferenceVideos(family?.referenceModel)}`}
        >
          <div className="studio-upload">
            {referenceClips.length > 0 ? (
              <ul className="studio-clip-list">
                {referenceClips.map((clip, index) => (
                  <li key={clip.id}>
                    <span className="studio-port-order-index">{index + 1}</span>
                    <span className="studio-port-order-label">{clip.label}</span>
                    <button
                      type="button"
                      className="studio-icon-button"
                      aria-label={t("Remove clip {count}", { count: index + 1 })}
                      onClick={() =>
                        setReferenceClips((current) =>
                          current.filter((entry) => entry.id !== clip.id),
                        )
                      }
                    >
                      <span aria-hidden>x</span>
                    </button>
                  </li>
                ))}
              </ul>
            ) : null}
            {clipError ? <ErrorMessage>{clipError}</ErrorMessage> : null}
            <div className="studio-upload-actions">
              {referenceClips.length < maxReferenceVideos(family?.referenceModel) ? (
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={() => setPicking("clip")}
                >
                  {referenceClips.length > 0 ? t("Add another clip") : t("Choose a clip")}
                </button>
              ) : null}
            </div>
            {referenceClips.length > 0 ? (
              <>
                <p className="studio-hint">
                  {t(
                    "Name them in the prompt as {mentions}, and start it with what you want done:",
                    {
                      mentions: referenceClips
                        .map((_, index) =>
                          referenceMention(family?.referenceModel, "video", index + 1),
                        )
                        .join(", "),
                    },
                  )}
                </p>
                <div className="studio-upload-actions">
                  {seedanceWorkflowsFor(family?.referenceModel)
                    .filter((recipe) => recipe.needsClip)
                    .map((recipe) => (
                      <button
                        key={recipe.id}
                        type="button"
                        className="btn btn-secondary"
                        title={recipe.description}
                        onClick={() =>
                          setPrompt((current) =>
                            current.startsWith(recipe.prefix) ? current : recipe.prefix,
                          )
                        }
                      >
                        {recipe.label}
                      </button>
                    ))}
                </div>
              </>
            ) : null}
          </div>
        </StudioField>
      ) : null}
      {effectiveSurface === "shot" && audioAllowed ? (
        <StudioField
          label={t("Reference audio")}
          hint={`${referenceAudio.length} / ${maxReferenceAudio(family?.referenceModel)}`}
        >
          <div className="studio-upload">
            {referenceAudio.length > 0 ? (
              <ul className="studio-clip-list">
                {referenceAudio.map((track, index) => (
                  <li key={track.id}>
                    <span className="studio-port-order-index">{index + 1}</span>
                    <span className="studio-port-order-label">{track.label}</span>
                    <button
                      type="button"
                      className="studio-icon-button"
                      aria-label={t("Remove track {count}", { count: index + 1 })}
                      onClick={() =>
                        setReferenceAudio((current) =>
                          current.filter((entry) => entry.id !== track.id),
                        )
                      }
                    >
                      <span aria-hidden>x</span>
                    </button>
                  </li>
                ))}
              </ul>
            ) : null}
            {audioError ? <ErrorMessage>{audioError}</ErrorMessage> : null}
            {referenceAudio.length < maxReferenceAudio(family?.referenceModel) ? (
              <div className="studio-upload-actions">
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={() => audioInputRef.current?.click()}
                >
                  {referenceAudio.length > 0 ? t("Add another track") : t("Choose a track")}
                </button>
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={() => setPicking("audio")}
                >
                  {t("From the gallery")}
                </button>
              </div>
            ) : null}
            <input
              ref={audioInputRef}
              type="file"
              accept="audio/*"
              hidden
              onChange={(event) => {
                const file = event.target.files?.[0];
                if (file) {
                  readInto(file, (dataUri) => {
                    // A device file has no gallery id; its name and size stand
                    // in, so picking the same track twice is still caught.
                    void addReferenceAudio(dataUri, {
                      id: `file:${file.name}:${file.size}`,
                      label: file.name,
                    });
                  });
                }
                event.target.value = "";
              }}
            />
            {referenceAudio.length > 0 ? (
              <p className="studio-hint">
                {t(
                  "Name them in the prompt as {mentions}. A track never travels alone, so keep a photo or a clip in play.",
                  {
                    mentions: referenceAudio
                      .map((_, index) =>
                        referenceMention(family?.referenceModel, "audio", index + 1),
                      )
                      .join(", "),
                  },
                )}
              </p>
            ) : null}
          </div>
        </StudioField>
      ) : null}
      {effectiveSurface === "video" ? (
        <>
          <StudioField label={t("Source clip")} hint={sourceVideoName || undefined}>
            <div className="studio-upload">
              {sourceVideo ? (
                // biome-ignore lint/a11y/useMediaCaption: user-picked source clip has no track
                <video src={sourceVideo} className="studio-upload-preview" controls muted />
              ) : null}
              <button
                type="button"
                className="btn btn-secondary"
                onClick={() => videoInputRef.current?.click()}
              >
                {sourceVideo ? t("Replace clip") : t("Choose a clip")}
              </button>
              {galleryVideos.length > 0 ? (
                <Select
                  value={null}
                  placeholder={t("Or pick from your gallery")}
                  ariaLabel={t("Pick a gallery clip")}
                  onChange={(path) => {
                    const artifact = galleryVideos.find((entry) => entry.path === path);
                    if (artifact) void pickGalleryVideo(artifact);
                  }}
                  options={galleryVideos.map((entry) => ({
                    value: entry.path,
                    label: entry.prompt ? entry.prompt.slice(0, 48) : entry.fileName,
                  }))}
                />
              ) : null}
              <input
                ref={videoInputRef}
                type="file"
                accept="video/mp4,video/quicktime,video/webm"
                hidden
                onChange={(event) => {
                  onPickVideoFile(event.target.files?.[0]);
                  event.target.value = "";
                }}
              />
            </div>
            {sourceVideoError ? <ErrorMessage>{sourceVideoError}</ErrorMessage> : null}
          </StudioField>
          {isUpscale ? (
            <StudioField label={t("Upscale")} hint={t("x1 enhances without resizing")}>
              <PillGroup
                options={[
                  { value: "1", label: "x1" },
                  { value: "2", label: "x2" },
                  { value: "4", label: "x4" },
                ]}
                value={upscaleFactor}
                onChange={setUpscaleFactor}
                ariaLabel={t("Upscale factor")}
              />
            </StudioField>
          ) : null}
        </>
      ) : null}
      {needsConsent ? (
        <label className="studio-consent">
          <input
            type="checkbox"
            checked={consent}
            onChange={(event) => {
              setConsent(event.currentTarget.checked);
              rememberSeedanceConsent(event.currentTarget.checked);
            }}
          />
          <span>
            {t(
              "I have the right to use this media and accept the model's face-media policy for anyone shown in it.",
            )}
            <span className="studio-consent-meta">
              {personMediaCaveat ??
                t("Seedance requires this before it will build a clip from a photo of a person.")}
            </span>
          </span>
        </label>
      ) : null}
      <StudioField label={t("Negative prompt")}>
        <textarea
          className="studio-textarea"
          rows={2}
          value={negativePrompt}
          placeholder={t("What to avoid (optional)")}
          onChange={(event) => setNegativePrompt(event.target.value)}
        />
      </StudioField>
    </>
  );

  /** Why the round button cannot be pressed, and what unblocks it. */
  const blocker: DockBlocker | undefined = needsOpeningFrame
    ? {
        text: t(
          "{model} starts from a frame, so it needs an opening frame as well as its reference photos. The photos steer the look from there.",
          { model: family?.name ?? t("This model") },
        ),
        actions: [
          {
            label: t("Choose an image"),
            onAction: () => {
              setHandoff(undefined);
              openingInputRef.current?.click();
            },
          },
          { label: t("From the gallery"), onAction: () => setPicking("opening") },
        ],
      }
    : missingFields.length > 0
      ? {
          text: t("This model needs {fields} before it will render.", {
            fields: missingFields.map((field) => field.replace(/_/g, " ")).join(", "),
          }),
        }
      : oversize
        ? { text: oversize }
        : needsConsent && !consent
          ? {
              text: t(
                "I have the right to use this media and accept the model's face-media policy for anyone shown in it.",
              ),
              actions: [
                {
                  label: t("Accept"),
                  onAction: () => {
                    setConsent(true);
                    rememberSeedanceConsent(true);
                  },
                },
              ],
            }
          : undefined;

  const scene = (
    <StageScene
      aspect={effectiveAspect || "16:9"}
      result={sceneResult}
      wait={sceneWait}
      waitLabel={t("Rendering")}
      reveal={reveal}
      onRevealEnd={() => setReveal(false)}
      idle={{
        seed: "video",
        hint:
          effectiveSurface === "video"
            ? t("Pick a clip to transform. The result will play here.")
            : t("Describe a shot. It will play here."),
      }}
    />
  );

  const attachments =
    effectiveSurface === "shot" && (openingFrame || references.length > 0) ? (
      <ul className="studio-desk-attachments" aria-label={t("Inputs")}>
        {openingFrame ? (
          <li>
            <img src={openingFrame} alt={t("Opening frame")} />
            <button
              type="button"
              className="studio-desk-attachment-remove"
              aria-label={t("Remove the opening frame")}
              onClick={() => {
                setHandoff(undefined);
                setOpeningFrame("");
              }}
            >
              <span aria-hidden>x</span>
            </button>
          </li>
        ) : null}
        {references.map((reference, index) => (
          // The same photo can be picked twice; its place is its identity.
          // biome-ignore lint/suspicious/noArrayIndexKey: position is the identity
          <li key={`${index}-${reference.slice(-24)}`}>
            <img src={reference} alt={t("Reference {count}", { count: index + 1 })} />
            <span className="studio-desk-attachment-tag">
              {referenceMention(family?.referenceModel, "image", index + 1)}
            </span>
            <button
              type="button"
              className="studio-desk-attachment-remove"
              aria-label={t("Remove reference {count}", { count: index + 1 })}
              onClick={() => setReferences((current) => current.filter((_, i) => i !== index))}
            >
              <span aria-hidden>x</span>
            </button>
          </li>
        ))}
      </ul>
    ) : null;

  const dock = (
    <Dock>
      <DockComposer
        value={prompt}
        onChange={setPrompt}
        placeholder={
          effectiveSurface === "video"
            ? isUpscale
              ? t("Optional note for the upscaler")
              : t("Describe how to restyle the clip")
            : openingFrame
              ? t("Describe the motion")
              : references.length > 0
                ? t("Describe the scene to build from the references")
                : t("Describe the scene and the motion")
        }
        ariaLabel={t("Prompt")}
        rewrite={{ kind: "shotPrompt", modelId: model?.id, modelName: family?.name }}
        cost={quoteCredits}
        canSend={canSubmit}
        onSend={start}
        sendLabel={t("Generate video")}
        blocker={blocker}
        tools={
          <>
            <ModelPickerChip
              label={t("Video model")}
              selectedId={family?.key ?? ""}
              entries={familiesForSurface.map((entry) =>
                videoFamilyEntry(entry, videoFamilyOption(entry).details),
              )}
              filters={effectiveSurface === "shot" ? videoDirectionFilters() : undefined}
              initialFilter={
                references.length > 0 || referenceClips.length > 0
                  ? "reference"
                  : openingFrame
                    ? "image"
                    : undefined
              }
              onSelect={setFamilyKey}
            />
            {durationOptions.length > 0 ? (
              <DockSelectChip
                label={t("Duration")}
                value={effectiveDuration}
                options={durationOptions}
                onChange={setDuration}
              />
            ) : null}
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
                format={formatResolution}
              />
            ) : null}
          </>
        }
      >
        {attachments}
        {model && variantHint(family, model) ? (
          <p className="stage-dock-hint studio-desk-variant">{variantHint(family, model)}</p>
        ) : null}
        {promptAdvice ? <p className="stage-dock-hint">{promptAdvice}</p> : null}
        {droppedReferences ? (
          <p className="stage-dock-hint">
            {t("{model} cannot take reference photos, so only the opening frame will be used.", {
              model: family?.name ?? t("This model"),
            })}
          </p>
        ) : null}
      </DockComposer>
    </Dock>
  );

  // A project's panel has no filmstrip: its chain says itself here, with the
  // way to the timeline.
  const chainLine = creation && onAssembleChain && activeChain.length > 1;
  const notices =
    failed.length > 0 ||
    running.length > 1 ||
    continuingId ||
    chainLine ||
    (handoffError && !openingFrame) ? (
      <div className="studio-desk-notices">
        {chainLine ? (
          <div className="stage-notice">
            <span>{t("Shot chain · {count} shots", { count: activeChain.length })}</span>
            <button
              type="button"
              className="stage-dock-action"
              onClick={() => onAssembleChain?.(chainCuts(activeChain))}
            >
              {t("Send to the timeline")}
            </button>
          </div>
        ) : null}
        {continuingId ? (
          <p className="stage-notice" role="status">
            {t("Reading the last frame of that clip.")}
          </p>
        ) : null}
        {handoffError && !openingFrame ? (
          <p className="stage-notice" data-tone="error" role="alert">
            {handoffError}
          </p>
        ) : null}
        {running.length > 1
          ? running.slice(1).map((entry) => (
              <div key={entry.job.id} className="stage-notice">
                <span>
                  {t("Rendering")} · {entry.job.model}
                  {entry.job.prompt ? ` · "${entry.job.prompt.slice(0, 48)}"` : ""}
                </span>
                <button
                  type="button"
                  className="stage-dock-action"
                  onClick={() => queue.stop(entry.job.id)}
                >
                  {t("Stop waiting")}
                </button>
              </div>
            ))
          : null}
        {failed.map((entry) => {
          // A constraint error names the field to fix and is the most useful
          // thing we can say, so it wins. Everything else goes through the
          // failure reader, which turns a backend's own vocabulary into
          // something to do next.
          const constraint = explainConstraintError(entry.message ?? "");
          const failure = constraint
            ? undefined
            : describeJobFailure({
                message: entry.message,
                status: entry.status,
                model: entry.job.model,
              });
          return (
            <div key={entry.job.id} className="stage-notice" data-tone="error" role="alert">
              {/* The backend's own words stay reachable on hover: the summary
               * is for acting on, the detail is for reporting. */}
              <span title={failure?.detail}>
                {constraint ?? failure?.text ?? t("The render failed.")}
                {" · "}
                {entry.job.model}
              </span>
              <span className="studio-card-actions">
                {failure?.retryable && entry.canRetry ? (
                  <button
                    type="button"
                    className="stage-dock-action"
                    onClick={() => void queue.retry(entry.job.id)}
                  >
                    {t("Start again")}
                  </button>
                ) : null}
                <button
                  type="button"
                  className="stage-dock-action"
                  onClick={() => queue.dismiss(entry.job.id)}
                >
                  {t("Dismiss")}
                </button>
              </span>
            </div>
          );
        })}
      </div>
    ) : undefined;

  return (
    <>
      <StudioDesk
        tools={
          availableSurfaces.length > 1 || creation ? (
            <>
              {availableSurfaces.length > 1 ? (
                <DeskTools
                  value={effectiveSurface}
                  onChange={(value) => {
                    setSurface(value);
                    setFamilyKey("");
                  }}
                  label={t("What to build")}
                  options={availableSurfaces.map((entry) => ({
                    value: entry,
                    label: entry === "shot" ? t("New shot") : t("From video"),
                  }))}
                />
              ) : null}
              {creation ? (
                <WorkflowMenu options={workflowOptions} onChoose={chooseWorkflow} />
              ) : null}
            </>
          ) : undefined
        }
        scene={
          <>
            {scene}
            {onScene ? (
              <div className="studio-desk-scene-actions">
                <button
                  type="button"
                  className="stage-dock-action"
                  onClick={() => queue.stop(onScene.job.id)}
                >
                  {t("Stop waiting")}
                </button>
              </div>
            ) : null}
          </>
        }
        notice={notices}
        dock={dock}
        inspector={inspector}
        strip={
          <>
            {activeChain.length > 1 ? (
              <section className="studio-chain" aria-label={t("Shot chain")}>
                <div className="studio-chain-head">
                  <span className="studio-field-label">
                    {t("Shot chain · {count} shots", { count: activeChain.length })}
                    {chainSpend.known > 0
                      ? ` · ${chainSpend.known < chainSpend.total ? t("at least ") : ""}${formatCredits(chainSpend.credits)}`
                      : ""}
                  </span>
                  {onAssembleChain ? (
                    <button
                      type="button"
                      className="btn btn-secondary"
                      onClick={() => onAssembleChain(chainCuts(activeChain))}
                    >
                      {t("Send to the timeline")}
                    </button>
                  ) : null}
                </div>
                <ol className="studio-chain-list">
                  {activeChain.map((shot, index) => (
                    <li
                      key={shot.id}
                      className="studio-chain-shot"
                      data-continuing={shot.id === handoff?.artifactId ? "true" : undefined}
                    >
                      <span className="studio-chain-index">{index + 1}</span>
                      <span className="studio-chain-prompt" title={shot.prompt}>
                        {shot.prompt || shot.fileName}
                      </span>
                      {alternativeCount(shot, activeChain, videoArtifacts) > 0 ? (
                        <span
                          className="studio-chain-index"
                          title={t("Other takes continue from this shot")}
                        >
                          +{alternativeCount(shot, activeChain, videoArtifacts)}
                        </span>
                      ) : null}
                    </li>
                  ))}
                </ol>
                <p className="studio-field-note">
                  {t(
                    "Each shot is cut where the next one took over, so the seam is not played twice.",
                  )}
                </p>
              </section>
            ) : null}
            <Filmstrip
              kinds={["video"]}
              epoch={galleryEpoch}
              pending={running.length}
              onArtifactsChanged={setVideoArtifacts}
              onOpenGallery={onOpenGallery}
              onReusePrompt={(artifact) => setPrompt(artifact.prompt)}
              onContinue={(artifact) => void continueFrom(artifact)}
            />
          </>
        }
      />
      {picking ? (
        <GalleryPicker
          onClose={() => setPicking(undefined)}
          kinds={picking === "clip" ? CLIP_KINDS : picking === "audio" ? AUDIO_KINDS : undefined}
          title={
            picking === "clip"
              ? t("Pick a clip")
              : picking === "audio"
                ? t("Pick a track")
                : undefined
          }
          description={
            picking === "clip"
              ? t(
                  "Pick a clip to edit, extend or stitch. It travels with the request, so keep it short.",
                )
              : picking === "audio"
                ? t(
                    "Pick a track for the render to follow. It travels with the request, so keep it short.",
                  )
                : picking === "reference"
                  ? t(
                      "Pick an image you have already produced. It steers style and subject, alongside the opening frame.",
                    )
                  : t("Pick an image you have already produced.")
          }
          onPick={(dataUri, artifact, entry) => {
            // A face picked out of the bible brings its traits with it. Nothing
            // carries over between separately generated clips, so restating
            // "green coat, scar over the left brow" on this shot is the whole
            // difference between a character and a resemblance. Appended once:
            // a prompt that already says it is left alone.
            if (entry) setPrompt((current) => withInvariant(current, entry));
            if (picking === "clip") {
              void addReferenceClip(dataUri, artifact);
              return;
            }
            if (picking === "audio") {
              void addReferenceAudio(dataUri, {
                id: artifact.id,
                label: artifact.prompt || artifact.fileName,
              });
              return;
            }
            if (picking === "opening") {
              // Same reset the file input does: the handoff describes a frame
              // read out of a clip, and it would otherwise keep captioning a
              // picture it has nothing to do with - and overwrite it on the
              // next drag of the handoff slider.
              setHandoff(undefined);
              setOpeningFrame(dataUri);
            } else if (picking === "end") {
              setEndFrame(dataUri);
            } else {
              void addReference(dataUri);
            }
          }}
        />
      ) : null}
    </>
  );
}
