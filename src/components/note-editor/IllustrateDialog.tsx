/**
 * The window that makes a picture for a note (ADR-0177): the prompt, which
 * the person reads and edits before anything is spent; the Studio's image
 * model picker and its default; the format; and the price beside the one
 * button that spends. From a passage, a short call to a private text model
 * writes the first draft of the prompt; nothing leaves for an image model
 * until the person sends.
 *
 * It only queues. The render is a durable row, and the note shows its wait:
 * closing the note, the app or the phone does not lose it.
 */

import { IconCrossMedium } from "central-icons/IconCrossMedium";
import { type CSSProperties, useEffect, useId, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { requestAddCredits } from "../../lib/credits-events";
import { friendlyErrorMessage } from "../../lib/errors";
import { t } from "../../lib/i18n";
import { useKeyboardInset } from "../../lib/keyboard-inset";
import { useModalFocus } from "../../lib/modal-focus";
import {
  dismissIllustrationJob,
  draftIllustrationPrompt,
  type PromptDraft,
  queueIllustration,
  queueRefusal,
} from "../../lib/note-illustration";
import {
  defaultImageModel,
  estimateCostCredits,
  fetchMediaCatalog,
  imageGenerationModels,
  PREFERRED_IMAGE_MODELS,
  rememberImageModel,
} from "../../lib/studio/catalog";
import { describeJobFailure } from "../../lib/studio/job-errors";
import { modelSubtitle } from "../../lib/studio/model-subtitle";
import type { MediaCatalog } from "../../lib/studio/types";
import { effectiveOption } from "../studio/controls";
import { Dock, type DockBlocker, DockComposer } from "../studio/stage/Dock";
import { DockSelectChip } from "../studio/stage/DockChip";
import { ModelPickerChip } from "../studio/stage/ModelPicker";
import { Spinner } from "../ui/Spinner";
import type { IllustrateRequest } from "./noteImageInsert";
import "../studio/stage/stage.css";
import "../../styles/note-illustrate.css";

/** What the window is for, in its title. */
function titleOf(kind: IllustrateRequest["kind"]) {
  switch (kind) {
    case "passage":
      return t("Illustrate this passage");
    case "replace":
      return t("Replace with a generated image");
    case "again":
      return t("Make the image again");
    default:
      return t("Generate an image");
  }
}

export function IllustrateDialog({
  request,
  noteId,
  onClose,
  onQueued,
}: {
  request: IllustrateRequest;
  noteId: string;
  onClose: () => void;
  /** The render is queued under `jobId`: put its wait in the note. */
  onQueued: (jobId: string, request: IllustrateRequest) => void;
}) {
  const surface = useRef<HTMLDivElement>(null);
  const titleId = useId();
  useModalFocus(surface, { onClose, lockScroll: true, initialFocusSelector: "textarea" });
  const keyboardInset = useKeyboardInset();

  const [catalog, setCatalog] = useState<MediaCatalog | null>(null);
  const [catalogFailed, setCatalogFailed] = useState(false);
  const [prompt, setPrompt] = useState(request.prompt ?? "");
  const [draft, setDraft] = useState<PromptDraft | "writing" | null>(
    request.kind === "passage" ? "writing" : null,
  );
  const [modelId, setModelId] = useState(request.model ?? "");
  const [aspect, setAspect] = useState(request.aspectRatio ?? "");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<DockBlocker | undefined>(undefined);

  useEffect(() => {
    const abort = new AbortController();
    fetchMediaCatalog()
      .then(async (loaded) => {
        if (abort.signal.aborted) return;
        setCatalog(loaded);
        setModelId((current) =>
          current && imageGenerationModels(loaded).some((model) => model.id === current)
            ? current
            : (defaultImageModel(loaded)?.id ?? ""),
        );
        if (request.kind !== "passage") return;
        const written = await draftIllustrationPrompt(request.passage ?? "", loaded, abort.signal);
        if (abort.signal.aborted) return;
        // What the person typed while it was being written is theirs to keep.
        setPrompt((current) => (current.trim() ? current : written.prompt));
        setDraft(written);
      })
      .catch(() => {
        if (abort.signal.aborted) return;
        setCatalogFailed(true);
        setDraft(null);
      });
    return () => abort.abort();
  }, [request]);

  const models = useMemo(
    () => (catalog ? imageGenerationModels(catalog).filter((model) => !model.offline) : []),
    [catalog],
  );
  const model = models.find((entry) => entry.id === modelId);
  const recommendedId = PREFERRED_IMAGE_MODELS.find((id) =>
    models.some((entry) => entry.id === id),
  );
  const aspectOptions = model?.constraints?.aspectRatios ?? [];
  const effectiveAspect = effectiveOption(aspectOptions, aspect);
  const promptLimit = model?.constraints?.promptCharacterLimit;
  const cost =
    model && catalog
      ? estimateCostCredits(model, { multiplier: catalog.priceMultiplier })
      : undefined;
  const writing = draft === "writing";

  const send = async () => {
    if (!model || !prompt.trim() || busy) return;
    setBusy(true);
    setFailure(undefined);
    try {
      const jobId = await queueIllustration({
        noteId,
        model: model.id,
        prompt,
        aspectRatio: effectiveAspect || undefined,
        costCredits: cost,
        replace: request.replace,
      });
      rememberImageModel(model.id);
      if (request.swapJob) void dismissIllustrationJob(request.swapJob);
      onQueued(jobId, request);
      onClose();
    } catch (error) {
      const refusal = queueRefusal(error);
      if (refusal) {
        const described = describeJobFailure({
          message: refusal.message,
          status: refusal.status,
          model: model.id,
          backend: catalog?.backend,
        });
        setFailure({
          text: described.text,
          actions:
            refusal.status === 402
              ? [{ label: t("Add credits"), onAction: requestAddCredits }]
              : undefined,
        });
      } else {
        setFailure({
          text: friendlyErrorMessage(
            error,
            t("The image could not be asked for. Check the connection, then try again."),
          ),
        });
      }
    } finally {
      setBusy(false);
    }
  };

  const blocker: DockBlocker | undefined =
    failure ??
    (catalogFailed
      ? { text: t("The image models could not be loaded. Check the connection, then reopen this.") }
      : catalog && !models.length
        ? { text: t("No image model is available right now.") }
        : catalog && !model
          ? { text: t("Choose an image model first.") }
          : undefined);

  return createPortal(
    // biome-ignore lint/a11y/noStaticElementInteractions: a press on the backdrop closes, as Escape does from the keyboard
    <div
      className="note-illustrate-backdrop"
      style={{ "--keyboard-inset": `${keyboardInset}px` } as CSSProperties}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !busy) onClose();
      }}
    >
      <div
        ref={surface}
        className="stage note-illustrate"
        data-stage-room="app"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
      >
        <header className="note-illustrate-head">
          <h2 id={titleId}>{titleOf(request.kind)}</h2>
          <button
            type="button"
            className="note-illustrate-close"
            aria-label={t("Close")}
            title={t("Close")}
            onClick={onClose}
          >
            <IconCrossMedium size={16} aria-hidden />
          </button>
        </header>
        {request.kind === "passage" && request.passage ? (
          <blockquote className="note-illustrate-passage">{request.passage}</blockquote>
        ) : null}
        <Dock className="note-illustrate-dock">
          <DockComposer
            value={prompt}
            onChange={(next) => {
              setPrompt(next);
              setFailure(undefined);
            }}
            maxLength={promptLimit}
            placeholder={
              writing
                ? t("Writing a prompt from the passage…")
                : t("Describe the image to generate")
            }
            ariaLabel={t("Prompt")}
            cost={cost}
            canSend={Boolean(model && prompt.trim()) && !writing}
            busy={busy}
            onSend={() => void send()}
            sendLabel={t("Generate")}
            blocker={blocker}
            tools={
              catalog ? (
                <>
                  <ModelPickerChip
                    label={t("Image model")}
                    selectedId={model?.id ?? ""}
                    pinnedId={recommendedId}
                    entries={models.map((entry) => ({
                      id: entry.id,
                      name: entry.name,
                      subtitle: modelSubtitle(entry),
                      tags: entry.id === recommendedId ? [{ label: t("Recommended") }] : undefined,
                    }))}
                    onSelect={(id) => {
                      setModelId(id);
                      setFailure(undefined);
                    }}
                  />
                  {aspectOptions.length > 0 ? (
                    <DockSelectChip
                      label={t("Format")}
                      value={effectiveAspect}
                      options={aspectOptions}
                      onChange={setAspect}
                    />
                  ) : null}
                </>
              ) : (
                <Spinner />
              )
            }
          >
            {writing ? (
              <p className="note-illustrate-note" aria-live="polite">
                <Spinner /> {t("Writing a prompt from the passage…")}
              </p>
            ) : draft ? (
              <p className="note-illustrate-note">
                {draft.from === "model"
                  ? t("Written from the passage by a private model. Edit it as you like.")
                  : draft.reason}
              </p>
            ) : request.kind === "replace" ? (
              <p className="note-illustrate-note">
                {t(
                  "The new image is shown beside the current one. Nothing changes until you choose.",
                )}
              </p>
            ) : null}
          </DockComposer>
        </Dock>
      </div>
    </div>,
    document.body,
  );
}
