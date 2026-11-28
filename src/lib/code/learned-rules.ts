/**
 * Rules learned from the person's review (lot C8.5, ADR-0145): what the
 * window reports of the review, and the person's answer to each proposed
 * rule. Rust records, distills, admits and keeps (`code_learned_rules`);
 * nothing here decides what a rule may say.
 */

import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import type { HunkComment } from "./hunks";

/** What an instruction tells the agent (lot C8.5, second pass): a closed
 * list, and none permits. Rust writes the sentence, from the same catalog
 * as {@link learnedRuleText}. */
export type InstructionKind = "never" | "ask_before" | "avoid" | "prefer" | "always";

export const INSTRUCTION_KINDS: InstructionKind[] = [
  "never",
  "avoid",
  "ask_before",
  "prefer",
  "always",
];

export type LearnedRule =
  | { type: "instruction"; kind: InstructionKind; object: string; over?: string }
  | { type: "permission"; tool: string; pattern: string; action: "ask" | "deny" | string };

export type LearnedOrigin = {
  signal: string;
  run_id: string;
  gesture: "revert" | "comment" | "fix_request";
  at: string;
  path: string;
  part_print: string;
  /** The run's chat was deleted since; the rule stays as answered. */
  run_gone?: boolean;
};

export type LearnedProposal = {
  id: string;
  rule: LearnedRule;
  proposed: LearnedRule;
  why: string;
  from: LearnedOrigin[];
  /** What the card attributes the rule to: the person's words, or what they
   * reverted (never "your comment" for reverts alone). */
  basis: "comment" | "reverts";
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

/** A rule as the person reads it: an instruction exactly as Rust writes it
 * in AGENTS.md (the same sentences, the same catalog). */
export function learnedRuleText(rule: LearnedRule): string {
  if (rule.type === "instruction") {
    const object = rule.object.trim();
    switch (rule.kind) {
      case "never":
        return t("Never: “{object}”.", { object });
      case "ask_before":
        return t("Ask the person first, before: “{object}”.", { object });
      case "avoid":
        return t("Avoid: “{object}”.", { object });
      case "always":
        return t("Always: “{object}”.", { object });
      case "prefer":
        return t("Prefer “{object}” to “{over}”.", { object, over: (rule.over ?? "").trim() });
    }
  }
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

/** The kinds as the edit menu names them. */
export function instructionKindLabel(kind: InstructionKind): string {
  switch (kind) {
    case "never":
      return t("Never");
    case "ask_before":
      return t("Ask first");
    case "avoid":
      return t("Avoid");
    case "prefer":
      return t("Prefer");
    case "always":
      return t("Always");
  }
}

/** Where a rule comes from, in a sentence: the comment only when Rust
 * attributes it to the person's words. */
export function learnedOriginText(proposal: Pick<LearnedProposal, "basis" | "from">): string {
  if (proposal.basis === "reverts") {
    return t("From {count} parts you reverted.", { count: proposal.from.length });
  }
  const worded = proposal.from.filter((origin) => origin.gesture !== "revert");
  const first = worded[0];
  if (!first) return t("From {count} parts you reverted.", { count: proposal.from.length });
  return worded.length === 1
    ? t("From your comment on {path}.", { path: first.path })
    : t("From {count} of your comments.", { count: worded.length });
}

/** Whether a chat a rule comes from was deleted since. */
export function learnedRunGone(proposal: Pick<LearnedProposal, "from">): boolean {
  return proposal.from.some((origin) => origin.run_gone === true);
}
