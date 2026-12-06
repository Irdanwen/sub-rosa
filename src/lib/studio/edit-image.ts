import { t } from "../i18n";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { errorCode } from "../errors";
import {
  claimQueuedImageJob,
  readArtifactBase64,
  releaseQueuedImageJob,
  rememberQueuedImage,
} from "./artifacts";
import { isAsyncRetrySignal, MediaError, mediaRaw } from "./client";
import { MULTI_EDIT_OPERATOR_CAP } from "./retouch/request";
import type { MediaProxyResponse } from "./types";

/** Carpe Diem's multi-edit endpoint composes 1 to 3 source images. */
export const MAX_COMPOSE_IMAGES = MULTI_EDIT_OPERATOR_CAP;

/** Models whose edits exceed the sync edge cap: queue from the start. */
const HEAVY_EDIT_MODELS = ["gpt-image", "nano-banana-pro"];

function isHeavyEditModel(modelId: string): boolean {
  const id = modelId.toLowerCase();
  return HEAVY_EDIT_MODELS.some((prefix) => id.includes(prefix));
}

/** The edit endpoint returns raw image bytes for most models but a Venice-style
 * JSON envelope (`{images: [b64]}`) for some (e.g. `qwen-edit-uncensored`).
 * Accept both; return undefined while a queue job is still pending. */
function imageFromEditResponse(response: MediaProxyResponse): string | undefined {
  if (response.bodyBase64) return response.bodyBase64;
  const json = response.json as { images?: Array<string | { b64_json?: string }> } | undefined;
  const first = json?.images?.[0];
  if (typeof first === "string" && first.trim()) return first;
  if (first && typeof first === "object" && first.b64_json?.trim()) return first.b64_json;
  return undefined;
}

interface NativeImageJob {
  id: string;
  status: "queued" | "processing" | "completed" | "failed";
  error?: string;
  artifactPath?: string;
  artifactFileName?: string;
  artifactBytes?: number;
}

/** The Studio project a queued picture is filed into, asked for only when
 * the picture is actually queued, so a render answered on the spot makes no
 * project before it lands. */
export type ProjectOfRender = () => Promise<string | undefined>;

/** Native owns the request and durable polling. Subscribe before queueing so
 * an immediate completion cannot race the listener. On restart the ordinary
 * gallery job reconciliation recovers results without queueing a second edit. */
export async function nativeQueuedImage(
  base: string,
  body: Record<string, unknown>,
  source = "studio",
  /** The Studio project the picture belongs to: Rust files it there when
   * it lands, even if this webview never comes back (ADR-0170). */
  projectId?: string,
): Promise<string> {
  const jobId = crypto.randomUUID();
  claimQueuedImageJob(jobId);
  let handedOff = false;
  let resolveJob: (job: NativeImageJob) => void = () => {};
  const done = new Promise<NativeImageJob>((resolve) => {
    resolveJob = resolve;
  });
  const observe = (job: NativeImageJob) => {
    if (job.id === jobId && (job.status === "completed" || job.status === "failed"))
      resolveJob(job);
  };
  const unlisten = await listen<NativeImageJob>("june://media-job", (event) =>
    observe(event.payload),
  );
  const reconcile = () => {
    void invoke<NativeImageJob[] | null>("media_job_list")
      .then((jobs) => {
        const job = jobs?.find((entry) => entry.id === jobId);
        if (job) observe(job);
      })
      .catch(() => undefined);
  };
  const onVisible = () => {
    if (document.visibilityState === "visible") reconcile();
  };
  document.addEventListener("visibilitychange", onVisible);
  try {
    let submitted: NativeImageJob;
    try {
      submitted = await invoke<NativeImageJob>("media_job_queue", {
        request: {
          jobId,
          kind: "image",
          model: body.model,
          prompt: body.prompt,
          extension:
            base === "/image/generate" &&
            (body.format === "webp" || body.format === "jpeg" || body.format === "jpg")
              ? body.format
              : "png",
          queuePath: `${base}/queue`,
          queueBody: body,
          retrievePath: `${base}/retrieve`,
          urlFields: ["image_url", "url"],
          source,
          projectId,
        },
      });
    } catch (error) {
      // The provider explicitly refused this submission. Rust emitted the
      // failed row while our claim was active, so no other observer owns it.
      // Leave uncertain transport failures durable for provider-history review.
      if (errorCode(error) === "media_job_queue_failed")
        await invoke("media_job_dismiss", { id: jobId }).catch(() => undefined);
      throw error;
    }
    observe(submitted);
    reconcile();
    const job = await done;
    if (job.status === "failed") {
      await invoke("media_job_dismiss", { id: job.id }).catch(() => undefined);
      throw new MediaError(job.error ?? "The edit failed.", { status: 0 });
    }
    if (!job.artifactPath)
      throw new MediaError(t("The edit finished but its file is missing."), { status: 0 });
    if (!job.artifactFileName)
      throw new MediaError(t("The edit finished but its file is missing."), { status: 0 });
    const base64 = await readArtifactBase64({ path: job.artifactPath });
    rememberQueuedImage(
      base64,
      { path: job.artifactPath, fileName: job.artifactFileName, bytes: job.artifactBytes ?? 0 },
      job.id,
      source,
    );
    handedOff = true;
    return base64;
  } catch (error) {
    if (
      !(error instanceof Error) &&
      error &&
      typeof error === "object" &&
      "message" in error &&
      typeof error.message === "string"
    )
      throw new Error(t(error.message));
    throw error;
  } finally {
    if (!handedOff) releaseQueuedImageJob(jobId);
    document.removeEventListener("visibilitychange", onVisible);
    unlisten();
  }
}

/**
 * Edit an image (`image` is a data URI). Heavy models queue directly; sync
 * requests that bounce off the edge cap (502, or the backend's explicit
 * "use the async queue" rejection) retry through the queue.
 */
export async function editImage(
  modelId: string,
  prompt: string,
  imageDataUri: string,
  project?: ProjectOfRender,
): Promise<string> {
  const body: Record<string, unknown> = {
    model: modelId,
    prompt,
    image: imageDataUri,
    safe_mode: false,
  };
  if (isHeavyEditModel(modelId)) {
    return nativeQueuedImage("/image/edit", body, "studio", await project?.());
  }
  try {
    const response = await mediaRaw("/image/edit", body);
    const image = imageFromEditResponse(response);
    if (!response.ok || !image) {
      throw new MediaError("The edit did not return an image.", { status: response.status });
    }
    return image;
  } catch (syncError) {
    if (isAsyncRetrySignal(syncError)) {
      return nativeQueuedImage("/image/edit", body, "studio", await project?.());
    }
    throw syncError;
  }
}

/**
 * Compose several source images into one, driven by a prompt (Carpe Diem's
 * `/image/multi-edit`). Accepts 1 to {@link MAX_COMPOSE_IMAGES} data URIs; a
 * single image degrades to a plain {@link editImage}. The multi-capable models
 * are all heavy, so compositions always go through the async queue.
 */
export async function composeImages(
  modelId: string,
  prompt: string,
  imageDataUris: string[],
  options: { aspectRatio?: string } = {},
): Promise<string> {
  const images = imageDataUris.filter((uri) => uri.trim());
  if (images.length > MAX_COMPOSE_IMAGES)
    throw new MediaError(t("Choose at most three reference images."), { status: 0 });
  if (images.length === 0) {
    throw new MediaError("Add at least one image to compose.", { status: 0 });
  }
  // A frame for a shot has to come out in the shot's format. `/image/edit`
  // follows its input; `/image/multi-edit` takes `aspect_ratio` (checked
  // against the operator on 2026-09-29: a square first input came back 16:9)
  // and accepts a single image, so a format sends even one image there.
  if (images.length === 1 && !options.aspectRatio) {
    return editImage(modelId, prompt, images[0]);
  }
  return nativeQueuedImage("/image/multi-edit", {
    model: modelId,
    prompt,
    images,
    ...(options.aspectRatio ? { aspect_ratio: options.aspectRatio } : {}),
    safe_mode: false,
  });
}

/**
 * Produce a transparent cutout (binary `image/png` with alpha) via Venice's
 * dedicated `/image/background-remove` endpoint. Accepts a data URI or raw
 * base64 (the endpoint wants plain base64). Venice-only today: the Carpe Diem
 * operator's catalog lists `bria-bg-remover` but no route accepts it (probed
 * 2026-07-20: `/image/background-remove` 404s, edit and generate reject the
 * model id) — gate callers with `supportsBackgroundRemoval`.
 */
export async function removeBackground(imageDataUriOrBase64: string): Promise<string> {
  const image = imageDataUriOrBase64.replace(/^data:[^,]*,/, "");
  const response = await mediaRaw("/image/background-remove", { image });
  if (!response.ok || !response.bodyBase64) {
    throw new MediaError("The cutout did not return an image.", { status: response.status });
  }
  return response.bodyBase64;
}

/** Upscale a gallery image (raw base64 in, base64 out, scale 2 to 4). */
export async function upscaleImage(base64: string, scale: 2 | 3 | 4): Promise<string> {
  const response = await mediaRaw("/image/upscale", { image: base64, scale });
  if (!response.ok || !response.bodyBase64) {
    throw new MediaError("The upscale did not return an image.", { status: response.status });
  }
  return response.bodyBase64;
}
