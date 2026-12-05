/**
 * The team's digest as the phone reads it, and the few words it shows (lot
 * C7.6). A sealed module (`code-run-mirrors-no-polling.test.ts`): it imports
 * only the language module and JSON, arms no clock and re-exports nothing, so
 * the phone's mirror readers reach nothing else through it. The desktop's
 * `team.ts` imports from here, never the other way.
 */

import { intlLocale, t } from "../i18n";
import events from "./team-events.json";

export const TEAM_MAX_REPRISES: number = events.maxReprises;

export type TeamStatus = "running" | "waiting" | "stopped" | "finished" | "failed";
export type TeamPhase =
  | "interview"
  | "mandate"
  | "checks"
  | "code"
  | "control"
  | "decision"
  | "finish";

const STATUSES: TeamStatus[] = ["running", "waiting", "stopped", "finished", "failed"];

type Rec = Record<string, unknown>;
const rec = (value: unknown): Rec | null =>
  value && typeof value === "object" && !Array.isArray(value) ? (value as Rec) : null;
const num = (value: unknown): value is number =>
  typeof value === "number" && Number.isFinite(value);
const str = (value: unknown): value is string => typeof value === "string";

export function formatUsd(value: number): string {
  return `$${value.toLocaleString(intlLocale(), { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
}

export function phaseLabel(phase: TeamPhase): string {
  switch (phase) {
    case "interview":
      return t("Interview");
    case "mandate":
      return t("Mandate");
    case "checks":
      return t("Checks");
    case "code":
      return t("Code");
    case "control":
      return t("Control");
    case "decision":
      return t("Decision");
    default:
      return t("Finish");
  }
}

/** The words a line ended with, as the person reads them. A word this build
 * does not know is shown as it is, never as a verdict. */
export function outcomeLabel(outcome: string | null, neverStarted = false): string {
  if (outcome === "silent" && neverStarted) return t("Did not start");
  switch (outcome) {
    case null:
      return t("In progress");
    case "ok":
      return t("Done");
    case "adopted":
      return t("Checks adopted");
    case "refused":
      return t("Checks refused");
    case "handoff":
      return t("Handoff note");
    case "question":
      return t("Question for the pilot");
    case "silent":
      return t("Nothing readable");
    case "unstarted":
      // The phone's digest says it as a word of its own (the desktop's view
      // carries `neverStarted` beside `silent`).
      return t("Did not start");
    case "green":
      return t("Checks pass");
    case "green_unverified":
      return t("Checks pass, not independently run");
    case "red":
      return t("Checks fail");
    case "tampered":
      return t("A check or the harness was touched");
    case "not_verifiable":
      return t("Cannot be verified");
    case "print_changed":
      return t("The adopted checks changed");
    case "held":
      return t("Held");
    case "not_held":
      return t("Not held");
    case "done":
      return t("Task done");
    case "retry":
      return t("Back to the coder");
    case "pilot":
      return t("The pilot decides");
    case "finished":
      return t("Finished");
    case "lost":
      return t("Lost, may have been billed");
    case "escaped":
      return t("Wrote outside its tree");
    default:
      return outcome;
  }
}

// --- The digest a run mirror carries (the phone) ---

export type TeamDigestTask = {
  n: number;
  title: string;
  kind: string;
  status: string;
  phase: string;
  outcome: string | null;
  retry: number;
  spent: number;
  budget: number;
};

export type TeamDigest = {
  v: 1;
  status: TeamStatus;
  waiting: "" | "decision" | "answer";
  composition: string;
  spent: number;
  cap: number;
  maybe: number;
  tasks: TeamDigestTask[];
  /** The pilot's open question: the card's number, the question's number in
   * its log (what an answer signs) and its text. */
  ask: { n: number; q: number; text: string } | null;
};

const DIGEST_KEYS = [
  "v",
  "status",
  "waiting",
  "composition",
  "spent",
  "cap",
  "maybe",
  "tasks",
  "ask",
];
const TASK_KEYS = ["n", "title", "kind", "status", "phase", "outcome", "retry", "spent", "budget"];

function exactly(record: Rec, keys: string[]) {
  const have = Object.keys(record);
  return have.length === keys.length && keys.every((key) => have.includes(key));
}

/** The team's digest from a run mirror, or `null` when any part of it is not
 * what this build reads: a later version, a key it does not know, a type that
 * is wrong. A digest is read whole or not at all, and the phone never shows
 * half of one. The mirror may also hold it as the JSON text it travels as. */
export function parseTeamDigest(raw: unknown): TeamDigest | null {
  let value = raw;
  if (typeof raw === "string") {
    try {
      value = JSON.parse(raw);
    } catch {
      return null;
    }
  }
  const digest = rec(value);
  if (!digest || !exactly(digest, DIGEST_KEYS) || digest.v !== 1) return null;
  if (!STATUSES.includes(digest.status as TeamStatus)) return null;
  if (digest.waiting !== "" && digest.waiting !== "decision" && digest.waiting !== "answer")
    return null;
  if (!str(digest.composition) || !num(digest.spent) || !num(digest.cap) || !num(digest.maybe)) {
    return null;
  }
  if (!Array.isArray(digest.tasks)) return null;
  for (const entry of digest.tasks) {
    const task = rec(entry);
    if (
      !task ||
      !exactly(task, TASK_KEYS) ||
      !num(task.n) ||
      !str(task.title) ||
      !str(task.kind) ||
      !str(task.status) ||
      !str(task.phase) ||
      !(task.outcome === null || str(task.outcome)) ||
      !num(task.retry) ||
      !num(task.spent) ||
      !num(task.budget)
    ) {
      return null;
    }
  }
  const ask = digest.ask === null ? null : rec(digest.ask);
  if (
    digest.ask !== null &&
    (!ask || !exactly(ask, ["n", "q", "text"]) || !num(ask.n) || !num(ask.q) || !str(ask.text))
  ) {
    return null;
  }
  return digest as unknown as TeamDigest;
}
