/**
 * Rules learned from the person's review (lot C8.5, ADR-0145): what the
 * window reports of the review, and the person's answer to each proposed
 * rule. Rust records, distills, admits and keeps (`code_learned_rules`);
 * nothing here decides what a rule may say.
 */

import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import type { HunkComment } from "./hunks";

/** A rule (lot C8.5, fourth pass): an instruction is one paragraph of the
 * person's comment, copied as they wrote it (the model only names it); a
 * reminder is what they reverted twice or more, which they write
 * themselves if they want a rule. */
export type LearnedRule =
  | { type: "instruction"; sentence: string }
  | { type: "permission"; tool: string; pattern: string; action: "ask" | "deny" | string }
  | { type: "reminder" };

/** Why the agent's runtime could not be asked (fifth pass: said exactly). */
export type LearnedUnjudged =
  | { kind: "not_installed" }
  | { kind: "unknown_command"; command: string }
  | { kind: "no_interpreter"; path: string }
  | { kind: "no_source"; path: string }
  | { kind: "failed" }
  | { kind: "timed_out" };

/** Why Sub Rosa does not write the folder's context file (fifth pass, B2,
 * B5, B6). */
export type LearnedUnwritable =
  | { kind: "not_a_file"; file: string }
  | { kind: "too_large"; file: string }
  | { kind: "read_only"; file: string }
  | { kind: "folder_read_only" }
  | { kind: "link"; file: string }
  | { kind: "masks"; file: string };

/** Why a paragraph is shown and never copied as it is (fifth pass, M1). */
export type LearnedHeld = "code_line" | "quote" | "too_long" | "not_alone";

/** Whether one engine reads the line in this folder (third pass, B1;
 * fourth pass: the runtime is asked, and may not be reachable). */
export type LearnedReading =
  | { reads: "yes" }
  | { reads: "shadowed"; by: string }
  | { reads: "blocked" }
  | { reads: "cut" }
  | { reads: "not_read" }
  | { reads: "unjudged"; why?: LearnedUnjudged }
  | { reads: "not_written"; why: LearnedUnwritable };

/** The file the line goes in (the one the agent's runtime loads, fourth
 * pass, M2), what reads it there, and a line of that file that only looks
 * like it (B2). */
export type LearnedReaders = {
  file?: string;
  runtime: LearnedReading;
  engines: LearnedReading;
  resembles?: string;
  /** Off macOS the runtime is asked without a jail (fifth pass, B4). */
  jailed?: boolean;
};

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
  /** The paragraph is shown, never copied as it is: the person writes the
   * rule, the field filled with it (fifth pass, M1). */
  held?: LearnedHeld;
  /** A permission proposed on its own: its paragraph is shown, not copied,
   * for this reason (fifth pass, B1). */
  apart?: LearnedHeld;
};

export type LearnedAnswer =
  | { answer: "accept" }
  | { answer: "accept_beside" }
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

/** The file an instruction goes in, as Rust said it (AGENTS.md before it
 * did). */
export function learnedFile(proposal: Pick<LearnedProposal, "readers" | "written">): string {
  return proposal.written ?? proposal.readers?.file ?? "AGENTS.md";
}

/** What one engine does with the line, as the card says it. */
function readingText(
  engine: "runtime" | "engines",
  reading: LearnedReading,
  file: string,
): string | null {
  switch (reading.reads) {
    case "yes":
      return null;
    case "shadowed":
      return engine === "runtime"
        ? t("The agent reads {by} in this folder, a file Sub Rosa does not write.", {
            by: reading.by,
          })
        : t("Claude Code and opencode read {by} first in this folder, not {file}.", {
            by: reading.by,
            file,
          });
    case "blocked":
      return t("The agent's scanner would ignore all of {file}.", { file });
    case "cut":
      return engine === "runtime"
        ? t(
            "The agent reads only the start and the end of {file}, and this line is in the middle.",
            {
              file,
            },
          )
        : t("Claude Code and opencode read only the start of {file}, and this line is past it.", {
            file,
          });
    case "not_read":
      return t("Claude Code and opencode do not read {file}.", { file });
    case "unjudged":
      return engine === "runtime" ? unjudgedText(reading.why) : null;
    case "not_written":
      return engine === "runtime" ? unwritableText(reading.why) : null;
  }
}

/** Why the runtime could not be asked, as the card says it: the reason,
 * nothing promised. */
export function unjudgedText(why: LearnedUnjudged | undefined): string {
  switch (why?.kind) {
    case "not_installed":
      return t(
        "No agent runtime is installed: none ships with this build, and none is in Sub Rosa's data folder at the version it pins. Nothing is written until one is.",
      );
    case "unknown_command":
      return t(
        "JUNE_HERMES_COMMAND names {command}, a command Sub Rosa cannot ask: it is neither a bundled launcher nor a virtual environment's hermes. Nothing is written.",
        { command: why.command },
      );
    case "no_interpreter":
      return t("The agent's runtime has no interpreter at {path}. Nothing is written.", {
        path: why.path,
      });
    case "no_source":
      return t("The agent's runtime has no source at {path}. Nothing is written.", {
        path: why.path,
      });
    case "timed_out":
      return t("The agent's runtime did not answer within 20 seconds. Nothing is written.");
    default:
      return t("The agent's runtime failed when Sub Rosa asked it. Nothing is written.");
  }
}

/** Why Sub Rosa does not write the folder's context file, the file named. */
export function unwritableText(why: LearnedUnwritable): string {
  switch (why.kind) {
    case "not_a_file":
      return t(
        "{file} in this folder is not a regular file, so the agent's runtime would wait on it. Sub Rosa writes nothing until it is one.",
        { file: why.file },
      );
    case "too_large":
      return t("{file} is larger than 96 KB, so Sub Rosa does not rewrite it.", {
        file: why.file,
      });
    case "read_only":
      return t("{file} is read-only, so Sub Rosa does not write it.", { file: why.file });
    case "folder_read_only":
      return t("This folder is read-only, so Sub Rosa writes no rule in it.");
    case "link":
      return t(
        "{file} is a link Sub Rosa does not write through: only an AGENTS.md that links to the CLAUDE.md beside it is.",
        { file: why.file },
      );
    case "masks":
      return t(
        "{file} is a link out of this folder and hides the rule: the agent would not read it. Sub Rosa writes nothing.",
        { file: why.file },
      );
  }
}

/** Why a paragraph is shown and not copied, as the card says it. `null`
 * when it is copied. */
export function learnedHeldText(proposal: Pick<LearnedProposal, "held" | "state">): string | null {
  if (proposal.state !== "pending") return null;
  switch (proposal.held) {
    case "code_line":
      return t(
        "This line is part of a code block in your comment, so Sub Rosa does not copy it as an instruction. Write the rule yourself.",
      );
    case "quote":
      return t(
        "This line quotes someone in your comment, so Sub Rosa does not copy it as an instruction. Write the rule yourself.",
      );
    case "too_long":
      return t(
        "This paragraph is longer than a rule Sub Rosa copies (600 characters). Write the rule yourself.",
      );
    case "not_alone":
      return t(
        "Read alone, this line does not say what it is about, so Sub Rosa does not copy it as it is. Write the rule yourself.",
      );
    default:
      return null;
  }
}

/** Why a permission is proposed on its own (fifth pass, B1). `null` when
 * its paragraph is proposed beside it. */
export function learnedApartText(proposal: Pick<LearnedProposal, "apart">): string | null {
  return proposal.apart
    ? t(
        "Proposed on its own: the paragraph that says it is shown above for you to write, not copied.",
      )
    : null;
}

/** Off macOS, the card says the runtime is asked without a jail (B4). */
export function learnedJailText(proposal: Pick<LearnedProposal, "readers">): string | null {
  return proposal.readers?.jailed === false
    ? t(
        "On this system, Sub Rosa asks the agent's runtime without a jail: the check can reach the network and write files.",
      )
    : null;
}

/** Which engines read an instruction's line in this folder (third pass,
 * B1), in which file (fourth pass, M2): said before "written", and instead
 * of it when no engine would read the line. `null` when Rust did not say. */
export function learnedReadersText(
  proposal: Pick<LearnedProposal, "readers" | "state" | "already_there" | "written">,
): string | null {
  const readers = proposal.readers;
  if (!readers) return null;
  const file = learnedFile(proposal);
  // The runtime not asked, or the file not written: the reason alone, and
  // nothing said of engines no one asked (fifth pass, B8).
  if (readers.runtime.reads === "unjudged" || readers.runtime.reads === "not_written") {
    return readingText("runtime", readers.runtime, file);
  }
  const notes = [
    readingText("runtime", readers.runtime, file),
    readingText("engines", readers.engines, file),
  ]
    .filter((note): note is string => note !== null)
    .join(" ");
  const none = readers.runtime.reads !== "yes" && readers.engines.reads !== "yes";
  if (proposal.state === "accepted") {
    if (none)
      return t("In {file}, but no engine reads it in this folder. {why}", { file, why: notes });
    const head = proposal.already_there
      ? t("Already in {file}: nothing was written.", { file })
      : t("Accepted, written in {file}. Sub Rosa asks again whether you trust this folder.", {
          file,
        });
    return notes ? `${head} ${notes}` : head;
  }
  if (none) return t("No engine would read this line in this folder. {why}", { why: notes });
  return notes || t("The agent and the command-line engines read {file} in this folder.", { file });
}

/** A line of the file that only looks like this one (fourth pass, B2): the
 * card shows both and asks. `null` when there is none. */
export function learnedResemblesText(
  proposal: Pick<LearnedProposal, "readers" | "state" | "written">,
): string | null {
  const existing = proposal.readers?.resembles;
  if (!existing || proposal.state !== "pending") return null;
  return t(
    "{file} already has a line that looks like this one: {line} Write yours only if it is another rule.",
    { file: learnedFile(proposal), line: existing },
  );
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
