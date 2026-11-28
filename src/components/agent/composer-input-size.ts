/**
 * How large the composer's input is against the model's context (moved out
 * of AgentWorkspace.tsx, which may only shrink: `file-size-ratchet.json`).
 * Pure: the message, its attachments' metadata and the catalog's models.
 */

import { modelSupportsTools } from "../../lib/model-privacy";
import type { VeniceModelDto } from "../../lib/tauri";
import type { ReportCategory } from "./composer/reportCategory";

const COMPOSER_TOKEN_ESTIMATE_CHARS_PER_TOKEN = 4;

/** What an attachment says of its size here, and nothing else. */
type SizedAttachment = {
  id: string;
  path: string;
  name: string;
  size?: number | null;
  attach: { status: string };
};

export type ComposerInputSizeWarning = {
  inputSignature: string;
  signature: string;
  estimatedTokens: number;
  contextLimit: number;
  modelName: string;
  switchModel?: VeniceModelDto;
};

export function composerInputSignatureFor({
  message,
  category,
  attachments,
  model,
}: {
  message: string;
  category: ReportCategory | null;
  attachments: SizedAttachment[];
  model?: VeniceModelDto;
}) {
  const attachmentSignature = composerAttachmentSignature(attachments);
  return [
    model?.id ?? "",
    positiveContextTokens(model?.contextTokens) ?? "",
    category ?? "",
    composerInputHash(`${message}\n${attachmentSignature}`),
  ].join(":");
}

export function oversizedComposerInputWarning({
  content,
  inputSignature,
  attachments,
  model,
  models,
}: {
  content: string;
  inputSignature: string;
  attachments: SizedAttachment[];
  model?: VeniceModelDto;
  models: VeniceModelDto[];
}): ComposerInputSizeWarning | null {
  const contextLimit = positiveContextTokens(model?.contextTokens);
  if (!contextLimit) return null;

  // The composer only has attachment metadata here. Treat file bytes as a
  // conservative character proxy so large pending files still get a warning.
  const attachmentCharacterProxy = attachments.reduce(
    (total, attachment) => total + nonNegativeAttachmentSize(attachment.size),
    0,
  );
  const estimatedTokens = Math.ceil(
    (content.length + attachmentCharacterProxy) / COMPOSER_TOKEN_ESTIMATE_CHARS_PER_TOKEN,
  );
  if (estimatedTokens <= contextLimit) return null;

  const signature = [
    inputSignature,
    model?.id ?? "",
    contextLimit,
    estimatedTokens,
    composerInputHash(content),
  ].join(":");

  return {
    inputSignature,
    signature,
    estimatedTokens,
    contextLimit,
    modelName: model?.name?.trim() || "the selected model",
    switchModel: largerContextModel({
      currentModel: model,
      estimatedTokens,
      currentContextLimit: contextLimit,
      models,
    }),
  };
}

function composerAttachmentSignature(attachments: SizedAttachment[]) {
  return attachments
    .map((attachment) =>
      [
        attachment.id,
        attachment.path,
        attachment.name,
        attachment.size ?? "",
        attachment.attach.status,
      ].join("|"),
    )
    .join("\n");
}

function positiveContextTokens(value?: number) {
  return typeof value === "number" && Number.isFinite(value) && value > 0
    ? Math.floor(value)
    : undefined;
}

function nonNegativeAttachmentSize(value?: number | null) {
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? Math.ceil(value) : 0;
}

function largerContextModel({
  currentModel,
  estimatedTokens,
  currentContextLimit,
  models,
}: {
  currentModel?: VeniceModelDto;
  estimatedTokens: number;
  currentContextLimit: number;
  models: VeniceModelDto[];
}) {
  const candidates = models
    .filter((model) => model.id !== currentModel?.id)
    .filter((model) => modelSupportsTools(model))
    .map((model) => ({ model, contextTokens: positiveContextTokens(model.contextTokens) }))
    .filter(
      (item): item is { model: VeniceModelDto; contextTokens: number } =>
        item.contextTokens !== undefined && item.contextTokens > currentContextLimit,
    );
  const sufficient = candidates
    .filter((item) => item.contextTokens >= estimatedTokens)
    .sort((a, b) => a.contextTokens - b.contextTokens);
  if (sufficient.length) return sufficient[0].model;
  return candidates.sort((a, b) => b.contextTokens - a.contextTokens)[0]?.model;
}

function composerInputHash(value: string) {
  let hash = 2166136261;
  for (let index = 0; index < value.length; index++) {
    hash ^= value.charCodeAt(index);
    hash = Math.imul(hash, 16777619);
  }
  return (hash >>> 0).toString(36);
}
