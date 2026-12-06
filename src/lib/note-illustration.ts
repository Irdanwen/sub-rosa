/**
 * Illustrating a note with a generated picture (ADR-0177).
 *
 * The render is a durable `media_jobs` row like every Studio generation
 * (ADR-0018): Rust queues it, polls it, downloads it into the gallery and
 * survives the note being closed, the phone locking and the app restarting.
 * The note holds the wait in its own file, `![](note-job:<id>)`, so the
 * picture's place survives all of that too, and syncs as what it is.
 *
 * When the render lands, this module turns it into an image of the note
 * (C1's storage, ADR-0171): the gallery file is copied into the note's
 * assets, filed in the gallery with its prompt, and `note-job:<id>` becomes
 * `note-asset:<file>`. An editor open on the note does the swap in its
 * document; a note that is closed is rewritten where it is stored. A small
 * ledger remembers each swap, so an editor that opens on an older copy of
 * the note still finds its picture.
 *
 * Replacing a picture already in the note is a proposal (ADR-0038): it is
 * shown beside the picture it would replace, in memory only, and lands only
 * when the person accepts it. The new picture stays in the gallery either way.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { t } from "./i18n";
import { modelPrivacyFlags } from "./model-privacy";
import { importNoteAssetFromGallery } from "./note-assets";
import { NOTE_ASSET_SCHEME, NOTE_JOB_SCHEME } from "./note-markdown";
import { registerDownloadedArtifactDurably } from "./studio/artifacts";
import { MEDIA_JOB_EVENT, type MediaJob } from "./studio/async-job";
import { mediaJson } from "./studio/client";
import type { MediaCatalog, MediaModel } from "./studio/types";
import { getNote, updateNote } from "./tauri";

/* ---- Whose job it is -------------------------------------------------- */

const SOURCE_PREFIX = "note:";

/** The `source` a note's generation is queued under. */
export function noteJobSource(noteId: string): string {
  return `${SOURCE_PREFIX}${noteId}`;
}

/** The note a job was queued for, if it was queued for one. */
export function noteOfJob(job: Pick<MediaJob, "source">): string | undefined {
  const source = job.source ?? "";
  if (!source.startsWith(SOURCE_PREFIX)) return undefined;
  return source.slice(SOURCE_PREFIX.length) || undefined;
}

/** What a note's job carries back with its result. */
export type IllustrationContext = {
  /** The format asked for, so the wait has the picture's shape. */
  aspectRatio?: string;
  /** The picture this one would replace: a proposal, never a swap. */
  replace?: string;
};

export function contextOf(job: Pick<MediaJob, "clientContext">): IllustrationContext {
  const context = job.clientContext ?? {};
  return {
    aspectRatio: typeof context.aspectRatio === "string" ? context.aspectRatio : undefined,
    replace: typeof context.replace === "string" ? context.replace : undefined,
  };
}

/* ---- What is known of each job -------------------------------------- */

const knownJobs = new Map<string, MediaJob>();
let listed = false;
let jobsVersion = 0;
const jobListeners = new Set<() => void>();

function jobsChanged() {
  jobsVersion += 1;
  for (const listener of jobListeners) listener();
}

function know(job: MediaJob) {
  knownJobs.set(job.id, job);
  jobsChanged();
}

function forget(jobId: string) {
  if (knownJobs.delete(jobId)) jobsChanged();
}

/** The row behind a waiting picture, as last seen. */
export function illustrationJob(jobId: string): MediaJob | undefined {
  return knownJobs.get(jobId);
}

/** Whether the rows have been read once: until then, a job not seen yet may
 * still be one of them, and is not yet "elsewhere". */
export function illustrationJobsListed(): boolean {
  return listed;
}

export function subscribeIllustrationJobs(listener: () => void) {
  jobListeners.add(listener);
  return () => {
    jobListeners.delete(listener);
  };
}

export function illustrationJobsVersion() {
  return jobsVersion;
}

/** For tests and the lab: forget everything this module holds. */
export function resetNoteIllustrations() {
  knownJobs.clear();
  proposals.clear();
  declined.clear();
  targets.clear();
  listed = false;
  jobsChanged();
  changed();
}

/* ---- The ledger of swaps ---------------------------------------------- */

const LEDGER_KEY = "os-june:note-illustrations";
const LEDGER_SIZE = 200;

type Ledger = Record<string, string>;

function readLedger(): Ledger {
  try {
    const parsed: unknown = JSON.parse(window.localStorage.getItem(LEDGER_KEY) ?? "{}");
    return parsed && typeof parsed === "object" ? (parsed as Ledger) : {};
  } catch {
    return {};
  }
}

/** The file a job became, once it has become one. */
export function resolvedAsset(jobId: string): string | undefined {
  const asset = readLedger()[jobId];
  return typeof asset === "string" && asset ? asset : undefined;
}

function remember(jobId: string, asset: string) {
  const ledger = readLedger();
  delete ledger[jobId];
  ledger[jobId] = asset;
  const entries = Object.entries(ledger).slice(-LEDGER_SIZE);
  try {
    window.localStorage.setItem(LEDGER_KEY, JSON.stringify(Object.fromEntries(entries)));
  } catch {
    // The swap in the note is what matters; the ledger only repairs old copies.
  }
}

/** `note-job:<job>` becomes `note-asset:<asset>`, everywhere in a body. */
export function landInMarkdown(markdown: string, jobId: string, asset: string): string {
  return markdown.split(`${NOTE_JOB_SCHEME}${jobId})`).join(`${NOTE_ASSET_SCHEME}${asset})`);
}

/* ---- Open editors ----------------------------------------------------- */

/** What an editor open on a note offers this module. */
export type IllustrationTarget = {
  /** Puts the file in place of the pictures waiting on `jobId`; how many. */
  land: (jobId: string, asset: string) => number;
};

const targets = new Map<string, Set<IllustrationTarget>>();

export function registerIllustrationTarget(noteId: string, target: IllustrationTarget) {
  const set = targets.get(noteId) ?? new Set();
  set.add(target);
  targets.set(noteId, set);
  return () => {
    set.delete(target);
    if (!set.size) targets.delete(noteId);
  };
}

/* ---- Replacements, proposed ------------------------------------------- */

export type Proposal = {
  jobId: string;
  noteId: string;
  /** The file of the picture it would replace. */
  target: string;
  model: string;
  prompt: string;
  status: "running" | "ready" | "failed";
  /** The new picture's file, once it is here. */
  asset?: string;
  error?: string;
  errorStatus?: number;
};

const proposals = new Map<string, Proposal>();
/** Offers the person set aside while the render was still running: when it
 * lands it goes to the gallery, and is not offered again. */
const declined = new Set<string>();
const proposalListeners = new Set<() => void>();
let proposalVersion = 0;

function changed() {
  proposalVersion += 1;
  for (const listener of proposalListeners) listener();
}

export function subscribeProposals(listener: () => void) {
  proposalListeners.add(listener);
  return () => {
    proposalListeners.delete(listener);
  };
}

export function proposalsVersion() {
  return proposalVersion;
}

/** The replacement offered for a picture of a note, if any. */
export function proposalFor(noteId: string | undefined, target: string): Proposal | undefined {
  for (const proposal of proposals.values()) {
    if ((noteId === undefined || proposal.noteId === noteId) && proposal.target === target) {
      return proposal;
    }
  }
  return undefined;
}

export function offerProposal(proposal: Proposal) {
  for (const [id, existing] of proposals) {
    if (existing.noteId === proposal.noteId && existing.target === proposal.target) {
      proposals.delete(id);
    }
  }
  proposals.set(proposal.jobId, proposal);
  changed();
}

function updateProposal(jobId: string, patch: Partial<Proposal>) {
  const current = proposals.get(jobId);
  if (!current) return;
  proposals.set(jobId, { ...current, ...patch });
  changed();
}

function offerFromJob(job: MediaJob, noteId: string, target: string) {
  offerProposal({
    jobId: job.id,
    noteId,
    target,
    model: job.model,
    prompt: job.prompt,
    status: "running",
  });
}

/** Accepted or set aside: either way the offer is gone. */
export function closeProposal(jobId: string) {
  if (proposals.delete(jobId)) changed();
}

/** "Keep the current one": the offer goes, and is not made again. A failed
 * render's row goes with it; a running one still lands in the gallery. */
export function declineProposal(jobId: string) {
  const proposal = proposals.get(jobId);
  declined.add(jobId);
  closeProposal(jobId);
  if (proposal?.status === "failed") void dismissIllustrationJob(jobId);
}

/* ---- The prompt, written from a passage ------------------------------- */

const ILLUSTRATE_SYSTEM =
  "You write one prompt for an image model, to illustrate a passage of someone's notes. Describe a single concrete picture: its subject, setting, light, composition and style. Put no words or letters in the picture unless the passage asks for them. Write in the passage's language. Reply with the prompt only, with no preamble and no quotes, in at most 80 words.";

/** Small text models make the best prompt writers. `llama-3.2-3b` is private
 * on Carpe Diem and wrote a good French prompt in the trial (2026-12-04). */
const DRAFT_MODEL_PREFERENCE = ["llama-3.2-3b", "qwen3-5-9b", "mistral-small", "llama-3.3-70b"];

/** The passage is read whole up to here; a prompt needs no more. */
const PASSAGE_LIMIT = 2000;

/**
 * The text model that may read the passage: one whose provider keeps
 * nothing (private mode), never an anonymous or unknown one, since the
 * passage is the person's own notes.
 */
export function privateDraftModel(catalog: MediaCatalog): MediaModel | undefined {
  const usable = catalog.models.filter(
    (model) =>
      model.mediaType === "text" &&
      !model.offline &&
      // End-to-end encrypted models need the client to encrypt; this plain
      // call cannot reach them.
      !model.id.toLowerCase().startsWith("e2ee-") &&
      modelPrivacyFlags({ privacy: model.privacy, traits: [] }).private,
  );
  for (const preferred of DRAFT_MODEL_PREFERENCE) {
    const hit = usable.find((model) => model.id.toLowerCase().includes(preferred));
    if (hit) return hit;
  }
  return usable[0];
}

export type PromptDraft = {
  prompt: string;
  /** "model": written by a private model; "passage": the passage itself. */
  from: "model" | "passage";
  /** Why the passage itself is the prompt, when it is. */
  reason?: string;
};

function passageAsPrompt(passage: string) {
  return passage.replace(/\s+/g, " ").trim().slice(0, 600);
}

/**
 * A prompt for a picture of the passage, written by a short call to a private
 * text model. It is a draft the person reads and edits before anything is
 * spent, so a failure is no failure: the passage itself becomes the draft,
 * and the reason is said.
 */
export async function draftIllustrationPrompt(
  passage: string,
  catalog: MediaCatalog,
  signal?: AbortSignal,
): Promise<PromptDraft> {
  const text = passage.trim().slice(0, PASSAGE_LIMIT);
  const model = privateDraftModel(catalog);
  if (!model) {
    return {
      prompt: passageAsPrompt(text),
      from: "passage",
      reason: t("No private text model is available, so the passage itself is the prompt."),
    };
  }
  try {
    const response = await mediaJson<{ choices?: Array<{ message?: { content?: unknown } }> }>(
      "/chat/completions",
      {
        model: model.id,
        messages: [
          { role: "system", content: ILLUSTRATE_SYSTEM },
          { role: "user", content: text },
        ],
        max_tokens: 220,
        temperature: 0.6,
      },
      signal,
    );
    const content = response.choices?.[0]?.message?.content;
    const prompt =
      typeof content === "string"
        ? content
            // A reasoning model may think aloud first; only the answer is a prompt.
            .replace(/<think>[\s\S]*?<\/think>/g, "")
            .trim()
            .replace(/^"|"$/g, "")
            .trim()
        : "";
    if (prompt) return { prompt, from: "model" };
  } catch (error) {
    if (signal?.aborted) throw error;
  }
  return {
    prompt: passageAsPrompt(text),
    from: "passage",
    reason: t(
      "The prompt could not be written from the passage, so the passage itself is the prompt.",
    ),
  };
}

/* ---- Sending it ------------------------------------------------------- */

export type IllustrationRequest = {
  noteId: string;
  model: string;
  prompt: string;
  aspectRatio?: string;
  costCredits?: number;
  /** The picture this one would replace. */
  replace?: string;
};

/** The request a note's picture is queued with. */
export function illustrationBody(request: IllustrationRequest): Record<string, unknown> {
  const body: Record<string, unknown> = {
    model: request.model,
    prompt: request.prompt.trim(),
    variants: 1,
    // A note keeps its pictures and syncs them: the lighter file.
    format: "webp",
    hide_watermark: true,
    safe_mode: false,
  };
  if (request.aspectRatio) body.aspect_ratio = request.aspectRatio;
  return body;
}

/**
 * Queue the render as a durable row and return its id, which is what the
 * note writes (`note-job:<id>`). Rust records the row before the paid call
 * and never repeats it on its own (ADR-0018): one gesture, one payment.
 */
export async function queueIllustration(request: IllustrationRequest): Promise<string> {
  const jobId = crypto.randomUUID();
  const context: IllustrationContext = {};
  if (request.aspectRatio) context.aspectRatio = request.aspectRatio;
  if (request.replace) context.replace = request.replace;
  let queued: MediaJob | null;
  try {
    queued = await invoke<MediaJob>("media_job_queue", {
      request: {
        jobId,
        kind: "image",
        model: request.model,
        prompt: request.prompt.trim(),
        extension: "webp",
        queuePath: "/image/generate/queue",
        queueBody: illustrationBody(request),
        retrievePath: "/image/generate/retrieve",
        urlFields: ["image_url", "url"],
        costCredits: request.costCredits,
        source: noteJobSource(request.noteId),
        clientContext: context,
      },
    });
  } catch (error) {
    // A clear refusal (no credits, a model that will not take this request)
    // made nothing: its row goes, and the window says what to do. A transport
    // failure leaves its row, as the Studio does, in case the render exists.
    if (queueRefusal(error)) await dismissIllustrationJob(jobId);
    throw error;
  }
  if (queued?.id === jobId) know(queued);
  if (request.replace) {
    offerProposal({
      jobId,
      noteId: request.noteId,
      target: request.replace,
      model: request.model,
      prompt: request.prompt.trim(),
      status: "running",
    });
  }
  return jobId;
}

/** Forget a job for good (a failure the person dealt with). */
export function dismissIllustrationJob(jobId: string): Promise<void> {
  forget(jobId);
  return invoke<void>("media_job_dismiss", { id: jobId }).catch(() => undefined);
}

/** The failure a refused submission carries: Rust's `media_job_queue_failed`,
 * with the provider's status. */
export function queueRefusal(error: unknown): { message: string; status?: number } | undefined {
  if (!error || typeof error !== "object") return undefined;
  const record = error as { code?: unknown; message?: unknown; details?: { status?: unknown } };
  if (record.code !== "media_job_queue_failed") return undefined;
  const status = record.details?.status;
  return {
    message: typeof record.message === "string" ? record.message : "",
    status: typeof status === "number" ? status : undefined,
  };
}

/**
 * The same picture asked for again, after a failure: a new row (a new
 * payment, which the person asked for by pressing the button), and the old
 * row goes. Returns the new job's id, which the waiting picture now names.
 */
export async function retryIllustration(job: MediaJob, overrides: { model?: string } = {}) {
  const noteId = noteOfJob(job);
  if (!noteId) throw new Error("not a note's picture");
  const context = contextOf(job);
  const next = await queueIllustration({
    noteId,
    model: overrides.model ?? job.model,
    prompt: job.prompt,
    aspectRatio: context.aspectRatio,
    costCredits: job.costCredits,
    replace: context.replace,
  });
  await dismissIllustrationJob(job.id);
  if (context.replace) closeProposal(job.id);
  return next;
}

/* ---- When it lands ---------------------------------------------------- */

const settling = new Set<string>();

/**
 * File a finished job of a note: the note's copy, the gallery entry, the swap
 * (or the offer, for a replacement), then the row goes. Each step is safe to
 * repeat, so a crash between two of them only repeats the first ones.
 */
export async function settleIllustration(job: MediaJob): Promise<void> {
  const noteId = noteOfJob(job);
  if (!noteId || job.kind !== "image" || settling.has(job.id)) return;
  know(job);
  const context = contextOf(job);
  if (job.status === "failed") {
    if (context.replace) {
      if (declined.has(job.id)) {
        await dismissIllustrationJob(job.id);
        return;
      }
      if (!proposals.has(job.id)) offerFromJob(job, noteId, context.replace);
      updateProposal(job.id, { status: "failed", error: job.error, errorStatus: job.errorStatus });
    }
    // The picture in the note says what happened and what to do; the row
    // stays until the person retries or removes it.
    return;
  }
  if (job.status !== "completed" || !job.artifactFileName || !job.artifactPath) {
    // Started before this launch: still worth offering.
    if (context.replace && !proposals.has(job.id) && !declined.has(job.id)) {
      offerFromJob(job, noteId, context.replace);
    }
    return;
  }
  settling.add(job.id);
  try {
    // Content-addressed: importing the same file twice names it the same.
    const asset = await importNoteAssetFromGallery(job.artifactFileName);
    await registerDownloadedArtifactDurably(
      { path: job.artifactPath, fileName: job.artifactFileName, bytes: job.artifactBytes ?? 0 },
      { kind: "image", model: job.model, prompt: job.prompt, costCredits: job.costCredits },
    );
    if (context.replace) {
      // The offer lives in memory from here (ADR-0038): the row has done its
      // work, and the picture is in the gallery whatever the person decides.
      if (!proposals.has(job.id) && !declined.has(job.id)) {
        offerFromJob(job, noteId, context.replace);
      }
      updateProposal(job.id, { status: "ready", asset: asset.id });
    } else {
      remember(job.id, asset.id);
      const open = targets.get(noteId);
      if (open?.size) {
        for (const target of open) target.land(job.id, asset.id);
      } else {
        const note = await getNote(noteId).catch(() => null);
        const body = note ? (note.editedContent ?? note.generatedContent ?? "") : "";
        const landed = landInMarkdown(body, job.id, asset.id);
        if (note && landed !== body) await updateNote({ noteId, editedContent: landed });
      }
    }
    await dismissIllustrationJob(job.id);
  } finally {
    settling.delete(job.id);
  }
}

/**
 * Started once per window, whichever shell is showing: a note's picture lands
 * whether or not the note, or the Studio, is on screen. An observer, not a
 * poll (ADR-0018): Rust's job events while awake, and a snapshot at start and
 * whenever the app comes back to the foreground.
 */
export function observeNoteIllustrations(): () => void {
  let stopped = false;
  const ingest = (job: MediaJob) => {
    if (stopped || !noteOfJob(job)) return;
    void settleIllustration(job).catch(() => undefined);
  };
  const snapshot = () => {
    void Promise.resolve()
      .then(() => invoke<MediaJob[] | null>("media_job_list"))
      .then((jobs) => {
        jobs?.forEach(ingest);
        listed = true;
        jobsChanged();
      })
      .catch(() => undefined);
  };
  const visible = () => {
    if (document.visibilityState === "visible") snapshot();
  };
  const unlisten = Promise.resolve()
    .then(() => listen<MediaJob>(MEDIA_JOB_EVENT, (event) => ingest(event.payload)))
    .catch(() => () => undefined);
  void unlisten.then(() => {
    if (!stopped) snapshot();
  });
  document.addEventListener("visibilitychange", visible);
  return () => {
    stopped = true;
    document.removeEventListener("visibilitychange", visible);
    void unlisten.then((stop) => stop()).catch(() => undefined);
  };
}
