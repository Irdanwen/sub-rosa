import { attachmentPromptPath } from "./agent-chat-transcript";
import { PRODUCT_NAME } from "./branding";
import { attachmentTextNote } from "./projects";

/** A file the person attached, as the prompt names it. */
export type PromptAttachment = {
  name: string;
  rootLabel: string;
  path: string;
  textPath?: string | null;
};

/** The text sent for a message with attachments: what the person typed, then
 * the block naming the files (the transcript hides it again,
 * `displayedComposerUserMessageText`). */
export function promptWithAttachments(message: string, attachments: PromptAttachment[]): string {
  if (!attachments.length) return message;
  return [
    message || "Use the attached file(s).",
    "",
    `Attached files copied into the ${PRODUCT_NAME} workspace:`,
    ...attachments.map(
      (attachment) =>
        `- ${attachment.name} (${attachment.rootLabel}): ${attachmentPromptPath(attachment.path)}${attachmentTextNote(attachment)}`,
    ),
    "",
    "Use these file paths when inspecting or operating on the files.",
  ].join("\n");
}
