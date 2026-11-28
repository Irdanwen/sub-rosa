/**
 * Rules learned from the person's review (lot C8.5, ADR-0145): what the
 * window reports of the review, and the person's answer to each proposed
 * rule. Rust records, distills, admits and keeps (`code_learned_rules`);
 * nothing here decides what a rule may say.
 */

import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import type { HunkComment } from "./hunks";

export type LearnedRule =
  | { kind: "instruction"; text: string }
  | { kind: "permission"; tool: string; pattern: string; action: "ask" | "deny" | string };

export type LearnedOrigin = {
  signal: string;
  run_id: string;
  gesture: "revert" | "comment" | "fix_request";
  at: string;
  path: string;
  part_print: string;
};

export type LearnedProposal = {
  id: string;
  rule: LearnedRule;
  proposed: LearnedRule;
  why: string;
  from: LearnedOrigin[];
  state: "pending" | "accepted" | "refused" | "withdrawn";
  edited: boolean;
  written?: string;
};

export type LearnedAnswer =
  | { answer: "accept" }
  | { answer: "edit"; rule: LearnedRule }
  | { answer: "refuse" }
  | { answer: "withdraw" };

const listeners = new Set<(proposals: LearnedProposal[]) => void>();

/** Hears every list the command returns, so the review shows new proposals
 * as soon as a distillation ends. */
export function onLearnedRules(listener: (proposals: LearnedProposal[]) => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

async function call(request: Record<string, unknown>): Promise<LearnedProposal[]> {
  const proposals = await invoke<LearnedProposal[]>("code_learned_rules", { request });
  for (const listener of listeners) listener(proposals);
  return proposals;
}

export function listLearnedRules(sessionId: string): Promise<LearnedProposal[]> {
  return call({ action: "list", sessionId });
}

/** The comments sent with "Ask for a fix", recorded as the person's words,
 * then distilled. Best effort: a review that teaches nothing says nothing. */
export function learnFromFixRequest(
  sessionId: string,
  comments: HunkComment[],
): Promise<LearnedProposal[]> {
  return call({
    action: "note",
    sessionId,
    noted: comments.map((comment) => ({
      gesture: "fix_request",
      path: comment.path,
      words: comment.text,
      part: `${comment.header}\n${comment.excerpt}`,
    })),
  });
}

export function answerLearnedRule(
  sessionId: string,
  id: string,
  answer: LearnedAnswer,
): Promise<LearnedProposal[]> {
  return call({ action: "answer", sessionId, id, ...answer });
}

/** A rule as the person reads it. */
export function learnedRuleText(rule: LearnedRule): string {
  if (rule.kind === "instruction") return rule.text;
  const asks = rule.action === "ask";
  switch (rule.tool) {
    case "terminal":
      return asks
        ? t("Ask before running {pattern}", { pattern: rule.pattern })
        : t("Never run {pattern}", { pattern: rule.pattern });
    case "write_file":
    case "patch":
      return asks
        ? t("Ask before writing {pattern}", { pattern: rule.pattern })
        : t("Never write {pattern}", { pattern: rule.pattern });
    default:
      return asks
        ? t("Ask before using {tool} on {pattern}", { tool: rule.tool, pattern: rule.pattern })
        : t("Never use {tool} on {pattern}", { tool: rule.tool, pattern: rule.pattern });
  }
}

/** Where a rule comes from, in a sentence. */
export function learnedOriginText(from: LearnedOrigin[]): string {
  const worded = from.filter((origin) => origin.gesture !== "revert");
  const reverted = from.length - worded.length;
  const first = worded[0];
  if (first && reverted === 0) {
    return worded.length === 1
      ? t("From your comment on {path}.", { path: first.path })
      : t("From {count} of your comments.", { count: worded.length });
  }
  if (first) {
    return t("From your comment on {path}, and from what you reverted.", { path: first.path });
  }
  return t("From {count} parts you reverted.", { count: reverted });
}
