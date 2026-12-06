/**
 * What a note shows of a picture being made for it (ADR-0177): the wait, in
 * the shape the picture will have; a failure, with the next thing to do; a
 * render that belongs to another device; and, beside a picture already in the
 * note, the replacement offered for it (ADR-0038), which lands only when the
 * person picks it.
 *
 * The wait is the Studio's own veil, so a render looks the same wherever it
 * was asked for. Everything here reads the rows through `note-illustration`;
 * nothing polls.
 */

import type { Editor } from "@tiptap/react";
import { IconDevices } from "central-icons/IconDevices";
import { IconExclamationTriangle } from "central-icons/IconExclamationTriangle";
import { type CSSProperties, useEffect, useState, useSyncExternalStore } from "react";
import { requestAddCredits } from "../../lib/credits-events";
import { friendlyErrorMessage } from "../../lib/errors";
import { t } from "../../lib/i18n";
import { noteAssetUrl } from "../../lib/note-assets";
import {
  closeProposal,
  contextOf,
  declineProposal,
  dismissIllustrationJob,
  illustrationJob,
  illustrationJobsListed,
  illustrationJobsVersion,
  type Proposal,
  proposalFor,
  proposalsVersion,
  resolvedAsset,
  retryIllustration,
  subscribeIllustrationJobs,
  subscribeProposals,
} from "../../lib/note-illustration";
import { describeJobFailure } from "../../lib/studio/job-errors";
import { Veil } from "../studio/stage/Veil";
import {
  landPendingImages,
  noteIdOf,
  removePendingImages,
  requestIllustration,
  swapPendingJob,
} from "./noteImageInsert";
import "../studio/stage/stage.css";

/** "16:9" as CSS, so the wait has the picture's shape. */
function aspectStyle(ratio: string | undefined): CSSProperties | undefined {
  const match = /^(\d+(?:\.\d+)?):(\d+(?:\.\d+)?)$/.exec(ratio ?? "");
  return match ? { aspectRatio: `${match[1]} / ${match[2]}` } : undefined;
}

function createdAt(value: string | undefined) {
  const parsed = Date.parse(value ?? "");
  return Number.isFinite(parsed) ? parsed : Date.now();
}

/* ---- A picture waiting on its render ----------------------------------- */

export function PendingIllustration({ editor, job: jobId }: { editor: Editor; job: string }) {
  useSyncExternalStore(subscribeIllustrationJobs, illustrationJobsVersion);
  const job = illustrationJob(jobId);
  const listed = illustrationJobsListed();
  const landed = resolvedAsset(jobId);
  const [working, setWorking] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  // An older copy of the note can still name a render that has landed: the
  // ledger knows its file, so the wait gives way to it at once.
  useEffect(() => {
    if (!landed) return;
    const timer = window.setTimeout(() => landPendingImages(editor, jobId, landed), 0);
    return () => window.clearTimeout(timer);
  }, [editor, jobId, landed]);

  const editable = editor.isEditable;
  const context = job ? contextOf(job) : {};

  const remove = () => {
    removePendingImages(editor, jobId);
    if (job) void dismissIllustrationJob(jobId);
  };
  const askAgain = (prompt: string) =>
    requestIllustration(editor, {
      kind: "again",
      pos: 0,
      prompt,
      swapJob: jobId,
      model: job?.model,
      aspectRatio: context.aspectRatio,
    });

  if (!landed && job?.status === "failed") {
    const failure = describeJobFailure({
      message: job.error,
      status: job.errorStatus,
      model: job.model,
    });
    const retry = async () => {
      setWorking(true);
      setNotice(null);
      try {
        const next = await retryIllustration(job);
        swapPendingJob(editor, jobId, next);
      } catch (error) {
        setNotice(friendlyErrorMessage(error, t("The image could not be asked for again.")));
      } finally {
        setWorking(false);
      }
    };
    return (
      <div className="note-image-failed" contentEditable={false}>
        <IconExclamationTriangle aria-hidden="true" />
        <span className="note-image-failed-title">{t("The image could not be made")}</span>
        <span className="note-image-failed-hint" role="alert">
          {notice ?? failure.text}
        </span>
        {editable ? (
          <span className="note-image-failed-actions">
            {job.errorStatus === 402 ? (
              <button type="button" className="btn btn-secondary" onClick={requestAddCredits}>
                {t("Add credits")}
              </button>
            ) : null}
            {failure.retryable || job.errorStatus === 402 ? (
              <button
                type="button"
                className="btn btn-secondary"
                disabled={working}
                onClick={() => void retry()}
              >
                {t("Try again")}
              </button>
            ) : null}
            <button
              type="button"
              className="btn btn-secondary"
              onClick={() => askAgain(job.prompt)}
            >
              {t("Change the prompt or model")}
            </button>
            <button type="button" className="btn btn-ghost" onClick={remove}>
              {t("Remove")}
            </button>
          </span>
        ) : null}
      </div>
    );
  }

  if (!landed && !job && listed) {
    // No row here: the picture was asked for on another device (its row is
    // there), or its row is gone. Honest about both.
    return (
      <div className="note-image-missing note-image-elsewhere" contentEditable={false}>
        <IconDevices aria-hidden="true" />
        <span className="note-image-missing-title">
          {t("This image is being made on another device")}
        </span>
        <span className="note-image-missing-hint">
          {t(
            "It appears here once that device has placed it and your devices have synced. If it was stopped there, make it again from here.",
          )}
        </span>
        {editable ? (
          <span className="note-image-failed-actions">
            <button type="button" className="btn btn-secondary" onClick={() => askAgain("")}>
              {t("Make it again")}
            </button>
            <button type="button" className="btn btn-ghost" onClick={remove}>
              {t("Remove")}
            </button>
          </span>
        ) : null}
      </div>
    );
  }

  const phase =
    job?.status === "processing" || job?.status === "completed" || landed ? "processing" : "queued";
  return (
    <div className="stage note-image-wait" style={aspectStyle(context.aspectRatio)}>
      <Veil
        wait={{
          seed: jobId,
          phase,
          startedAt: createdAt(job?.createdAt),
          label:
            job?.status === "completed" || landed
              ? t("Placing it in the note")
              : t("Making the image"),
        }}
      />
    </div>
  );
}

/* ---- A replacement, offered beside the picture -------------------------- */

export function ReplacementOffer({
  editor,
  asset,
  onAccept,
}: {
  editor: Editor;
  asset: string;
  /** Puts the new picture's file in this one's place. */
  onAccept: (asset: string) => void;
}) {
  useSyncExternalStore(subscribeProposals, proposalsVersion);
  const proposal = proposalFor(noteIdOf(editor), asset);
  if (!proposal) return null;
  return <Offer proposal={proposal} onAccept={onAccept} />;
}

function Offer({ proposal, onAccept }: { proposal: Proposal; onAccept: (asset: string) => void }) {
  const [notice, setNotice] = useState<string | null>(null);
  const [working, setWorking] = useState(false);

  const retry = async () => {
    const job = illustrationJob(proposal.jobId);
    if (!job) return;
    setWorking(true);
    setNotice(null);
    try {
      await retryIllustration(job);
    } catch (error) {
      setNotice(friendlyErrorMessage(error, t("The image could not be asked for again.")));
    } finally {
      setWorking(false);
    }
  };

  return (
    // biome-ignore lint/a11y/useSemanticElements: a figure's own region, not a form
    <div
      className="note-image-offer"
      contentEditable={false}
      role="group"
      aria-label={t("Replacement image")}
      data-status={proposal.status}
      onMouseDown={(event) => event.stopPropagation()}
    >
      {proposal.status === "ready" && proposal.asset ? (
        <img src={noteAssetUrl(proposal.asset)} alt={t("Replacement image")} draggable={false} />
      ) : proposal.status === "running" ? (
        <div className="stage note-image-wait">
          <Veil
            wait={{
              seed: proposal.jobId,
              phase: "processing",
              startedAt: createdAt(illustrationJob(proposal.jobId)?.createdAt),
              label: t("Making the image"),
            }}
          />
        </div>
      ) : null}
      <div className="note-image-offer-body">
        <span className="note-image-offer-title">
          {proposal.status === "ready"
            ? t("A new image for this place")
            : proposal.status === "running"
              ? t("A new image is being made for this place")
              : t("The new image could not be made")}
        </span>
        <span
          className="note-image-offer-hint"
          role={proposal.status === "failed" ? "alert" : undefined}
        >
          {notice ??
            (proposal.status === "failed"
              ? describeJobFailure({
                  message: proposal.error,
                  status: proposal.errorStatus,
                  model: proposal.model,
                }).text
              : t(
                  "Nothing changes until you choose. The new image stays in the gallery either way.",
                ))}
        </span>
        <span className="note-image-failed-actions">
          {proposal.status === "ready" && proposal.asset ? (
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => {
                if (proposal.asset) onAccept(proposal.asset);
                closeProposal(proposal.jobId);
              }}
            >
              {t("Use this image")}
            </button>
          ) : null}
          {proposal.status === "failed" ? (
            <button
              type="button"
              className="btn btn-secondary"
              disabled={working}
              onClick={() => void retry()}
            >
              {t("Try again")}
            </button>
          ) : null}
          <button
            type="button"
            className="btn btn-ghost"
            onClick={() => declineProposal(proposal.jobId)}
          >
            {t("Keep the current one")}
          </button>
        </span>
      </div>
    </div>
  );
}
