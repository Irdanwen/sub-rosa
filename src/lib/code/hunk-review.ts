/**
 * The review by hunk's gestures (lot C2.2): keep or revert one hunk (Rust,
 * `code_review_hunk`, decides and writes), and "Ask for a fix", which sends
 * the person's comments to the agent as their next message.
 */

import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import { currentChatSeams } from "./chat-seams";
import type { DiffHunk, HunkComment } from "./hunks";

export type HunkAction = "keep" | "revert";

export function actOnHunk(
  sessionId: string,
  path: string,
  hunk: Pick<DiffHunk, "index" | "text">,
  action: HunkAction,
  /** Also stage the kept part in the repository (lot C5.1). */
  stage = false,
): Promise<void> {
  return invoke<void>("code_review_hunk", {
    request: {
      sessionId,
      path,
      hunk: { index: hunk.index, text: hunk.text },
      action,
      stage: stage && action === "keep",
    },
  });
}

/** The message "Ask for a fix" sends: each comment with the place it is
 * about and the lines it covers, in the person's language. */
export function fixRequest(comments: HunkComment[]): string {
  const parts = comments.map((comment) => {
    const place =
      comment.lines.start === comment.lines.end
        ? t("{path}, line {line}", { path: comment.path, line: comment.lines.start })
        : t("{path}, lines {start} to {end}", {
            path: comment.path,
            start: comment.lines.start,
            end: comment.lines.end,
          });
    return `- ${place}: ${comment.text}\n\n\`\`\`diff\n${comment.header}\n${comment.excerpt}\n\`\`\``;
  });
  return `${t("Fix these points from my review of your changes:")}\n\n${parts.join("\n\n")}`;
}

/** Sends the comments to the agent, or, while it is busy with a turn, puts
 * them in the composer to send when it is done. Says which. */
export async function askForFix(
  sessionId: string,
  comments: HunkComment[],
): Promise<"sent" | "drafted"> {
  const seams = currentChatSeams();
  if (!seams) throw new Error(t("Open the chat to send your comments."));
  const text = fixRequest(comments);
  if (seams.isBusy(sessionId)) {
    seams.restoreDraft(sessionId, text);
    return "drafted";
  }
  await seams.send(sessionId, text);
  return "sent";
}
