/**
 * Rules learned from the person's review (lot C8.5, ADR-0145): what the
 * window reports of the review, and the person's answer to each proposed
 * rule. Rust records, distills, admits and keeps (`code_learned_rules`);
 * nothing here decides what a rule may say.
 */

import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import type { HunkComment } from "./hunks";

/** A rule (lot C8.5, third pass): an instruction is one whole sentence of
 * the person's comment, copied as they wrote it (the model only names it);
 * a reminder is what they reverted twice or more, which they write
 * themselves if they want a rule. */
export type LearnedRule =
  | { type: "instruction"; sentence: string }
  | { type: "permission"; tool: string; pattern: string; action: "ask" | "deny" | string }
  | { type: "reminder" };

/** Whether one engine reads the line in this folder (third pass, B1). */
export type LearnedReading =
  | { reads: "yes" }
  | { reads: "shadowed"; by: string }
  | { reads: "blocked" }
  | { reads: "cut" };

export type LearnedReaders = { runtime: LearnedReading; engines: LearnedReading };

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
  /** The sentence was in the section already: nothing was written. */
  already_there?: boolean;
  /** Which engines read the line in this folder, as Rust found it. */
  readers?: LearnedReaders;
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

/** A rule as the person reads it: an instruction is their sentence, exactly
 * as Rust writes it in AGENTS.md, never translated or rewritten. */
export function learnedRuleText(rule: LearnedRule, reverted = 2): string {
  if (rule.type === "instruction") return rule.sentence.trim();
  if (rule.type === "reminder") {
    return t("You reverted this {count} times. Write the rule yourself if you want one.", {
      count: reverted,
    });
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

/** What one engine does with the line, as the card says it. */
function readingText(engine: "runtime" | "engines", reading: LearnedReading): string | null {
  switch (reading.reads) {
    case "yes":
      return null;
    case "shadowed":
      return engine === "runtime"
        ? t("The agent reads {file} first in this folder, not AGENTS.md.", { file: reading.by })
        : t("Claude Code and opencode read {file} first in this folder, not AGENTS.md.", {
            file: reading.by,
          });
    case "blocked":
      return t("The agent's scanner would ignore all of AGENTS.md.");
    case "cut":
      return t(
        "Claude Code and opencode read only the start of AGENTS.md, and this line is past it.",
      );
  }
}

/** Which engines read an instruction's line in this folder (third pass,
 * B1): said before "written in AGENTS.md", and instead of it when no engine
 * would read the line. `null` when Rust did not say. */
export function learnedReadersText(
  proposal: Pick<LearnedProposal, "readers" | "state" | "already_there">,
): string | null {
  const readers = proposal.readers;
  if (!readers) return null;
  const notes = [readingText("runtime", readers.runtime), readingText("engines", readers.engines)]
    .filter((note): note is string => note !== null)
    .join(" ");
  const none = readers.runtime.reads !== "yes" && readers.engines.reads !== "yes";
  if (proposal.state === "accepted") {
    if (none)
      return t("In AGENTS.md, but no engine reads it in this folder. {why}", { why: notes });
    const head = proposal.already_there
      ? t("Already in AGENTS.md: nothing was written.")
      : t("Accepted, written in {file}. Sub Rosa asks again whether you trust this folder.", {
          file: "AGENTS.md",
        });
    return notes ? `${head} ${notes}` : head;
  }
  if (none) return t("No engine would read this line in this folder. {why}", { why: notes });
  return notes || t("The agent and the command-line engines read AGENTS.md in this folder.");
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
