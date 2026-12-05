/**
 * The phone's supervision of a code run (lot C6.3, ADR-0130 addendum): the
 * commands its screens call, and the pure helpers they read.
 *
 * Everything here is a read of the phone's own database or a signed write
 * that the synchronisation carries. A screen reads again when the
 * synchronisation says a pass brought something (`subrosa://sync-updated`),
 * never on a clock (src/test/code-run-mirrors-no-polling.test.ts).
 */
import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { t } from "../i18n";

/** A run as its mirror says it (`code::mirror::RunMirror`). */
export type RunMirror = {
  id: string;
  runId: string;
  deviceId: string | null;
  here: boolean;
  title: string;
  project: string;
  engine: string;
  mode: string;
  model: string | null;
  budgetUsd: number | null;
  spentUsd: number;
  status: string;
  phase: string;
  stepCount: number;
  steps: unknown;
  createdAt: string;
  updatedAt: string;
  endedAt: string | null;
  /** Lot C6.4: `false`, the run's agent works without an OS sandbox (a
   * server on Linux); `true`, its device says it works under one; absent
   * or null, its device did not say. */
  sandboxed?: boolean | null;
  /** Lot C7.6: the team's queue when a team works the run (a bounded digest,
   * read by `parseTeamDigest`), absent or null otherwise. Read only. */
  team?: unknown;
};

/** What the phone says of a run's sandbox (lot C6.4): `none` only on an
 * explicit `false`, `reported` only on an explicit `true`, and `unknown`
 * for anything else, never read as jailed. */
export type SandboxState = "none" | "reported" | "unknown";

export function sandboxState(run: Pick<RunMirror, "sandboxed"> | undefined): SandboxState {
  if (run?.sandboxed === false) return "none";
  if (run?.sandboxed === true) return "reported";
  return "unknown";
}

/** A request the desk published (`code::approvals::ApprovalRequest`). */
export type ApprovalRequest = {
  id: string;
  runId: string;
  deviceId: string | null;
  callId: string;
  tool: string;
  summary: string;
  rule: string;
  expiresAt: string;
  status: string;
  outcome: string | null;
  createdAt: string;
  updatedAt: string;
  answeredHere: boolean;
};

/** An approval key of the account (`code::approvals::KeyListing`). */
export type ApprovalKey = {
  id: string;
  deviceId: string;
  deviceName: string;
  declaredProtection: string;
  fingerprint: string;
  createdAt: string;
  revokedAt: string | null;
  here: boolean;
  acceptedHere: boolean;
};

/** A turn this phone sent (`code::phone::PhoneTurn`). */
export type PhoneTurn = {
  id: string;
  runId: string;
  kind: string;
  text: string;
  createdAt: string;
  /** What the desk said became of it (`code::phone::OUTCOMES`). */
  outcome: string | null;
};

/** A list as the command answers it, or none: never a shape to crash on. */
function rows<T>(value: T[] | null | undefined): T[] {
  return Array.isArray(value) ? value : [];
}

export function listRunMirrors() {
  return invoke<RunMirror[]>("code_run_mirrors_list").then(rows);
}

export function listApprovalRequests() {
  return invoke<ApprovalRequest[]>("code_approval_requests_list").then(rows);
}

export function listApprovalKeys() {
  return invoke<ApprovalKey[]>("code_approval_keys_list").then(rows);
}

export function listPhoneTurns(runId: string) {
  return invoke<PhoneTurn[]>("code_phone_turns_list", { runId }).then(rows);
}

/** Signs `once` or `deny` for a request (Face ID on the phone). */
export function decideApproval(requestId: string, choice: "once" | "deny") {
  return invoke<string>("code_approval_decide", { requestId, choice });
}

export function enrollApprovalKey(deviceName: string) {
  return invoke<string>("code_approval_key_enroll", { deviceName });
}

/** Accepts, on this desk, the key whose fingerprint it showed the person
 * (desktop only: `code::approvals::desk::code_approval_key_accept`). */
export function acceptApprovalKey(keyId: string, fingerprint: string) {
  return invoke<void>("code_approval_key_accept", { keyId, fingerprint });
}

export function revokeApprovalKey(keyId: string) {
  return invoke<void>("code_approval_key_revoke", { keyId });
}

/** Sends an instruction to a run, signed. */
export function sayToRun(runId: string, text: string) {
  return invoke<string>("code_phone_send", { runId, kind: "say", text });
}

/** Answers the pilot's open question of a team's card, signed (lot C7.6,
 * pass 2). `card` and `question` are the numbers the run's digest shows
 * (`team.ask`); the desk judges the gesture against its own loop. */
export function answerPilot(runId: string, card: number, question: number, text: string) {
  return invoke<string>("code_phone_send", { runId, kind: "answer", text, card, question });
}

/** Stops a run's turn, signed. */
export function stopRun(runId: string) {
  return invoke<string>("code_phone_send", { runId, kind: "stop", text: "" });
}

/** The event a pass of the synchronisation sends when something moved. */
export const SYNC_UPDATED_EVENT = "subrosa://sync-updated";

/**
 * A read of the phone's database, done on mount and again each time the
 * synchronisation says a pass brought something. Never on a clock.
 */
export function useSupervised<T>(load: () => Promise<T>, initial: T) {
  const [data, setData] = useState<T>(initial);
  const [loaded, setLoaded] = useState(false);
  const [failed, setFailed] = useState(false);
  const loadRef = useRef(load);
  loadRef.current = load;
  const reload = useCallback(async () => {
    try {
      setData(await loadRef.current());
      setFailed(false);
    } catch {
      setFailed(true);
    } finally {
      setLoaded(true);
    }
  }, []);
  useEffect(() => {
    void reload();
  }, [reload]);
  // The synchronisation's own event (`subrosa://sync-updated`), listened to
  // here rather than through `account-sync-events`, whose imports reach far
  // past the closed list (pass 2 of C6.3, M5).
  useEffect(() => {
    let disposed = false;
    const subscription = Promise.resolve(
      listen(SYNC_UPDATED_EVENT, () => {
        if (!disposed) void reload();
      }),
    ).catch(() => () => {});
    return () => {
      disposed = true;
      void subscription.then((unlisten) => unlisten?.());
    };
  }, [reload]);
  return { data, loaded, failed, reload };
}

// --- Pure helpers ----------------------------------------------------------

/** What the run's screen says of a turn this phone sent: the desk's
 * outcome, in a sentence, or that the Mac has not answered yet. Every word
 * of `code::phone::OUTCOMES` has its sentence; anything else reads as no
 * answer. */
export function turnState(turn: PhoneTurn): string {
  switch (turn.outcome) {
    case "delivered":
      return t("Given to the run.");
    case "not_delivered:no_session":
      return t("Not given: the run is not open on your Mac.");
    case "not_delivered:failed":
      return t("Not given: your Mac could not hand it to the run.");
    case "stopped":
      return t("Stopped.");
    case "not_stopped":
      return t("Not stopped: your Mac could not reach the run. It stays held.");
    case "answered":
      return t("Answered. Your Mac keeps it and the team goes on.");
    case "not_answered:closed":
      return t("Not kept: the question was already answered or is not open any more.");
    case "not_answered:refused":
      return t("Not kept: your Mac refused this answer.");
    case "not_answered:failed":
      return t("Not kept: your Mac could not record it. Answer on your computer.");
    case "not_stopped:session_lost":
      return t(
        "Not stopped: the run's session is gone on your Mac. Its tools stay refused until the run ends.",
      );
    // The desk refused the turn (L114): why, and what to do.
    case "not_accepted:key":
      return t(
        "Not accepted: your Mac has not accepted this phone's key. On your Mac, accept it in Settings, under Code approvals from your phone, then send it again.",
      );
    case "not_accepted:expired":
      return t("Not accepted: it reached your Mac too late. Send it again.");
    case "not_accepted:clock":
      return t(
        "Not accepted: the time on your phone is far from your Mac's. Set your phone's clock to automatic, then send it again.",
      );
    case "not_accepted:invalid":
      return t("Not accepted: your Mac could not check it. Send it again.");
    default:
      return t("Waiting for your Mac.");
  }
}

/** The tool and rule an intent's request carries (`code::phone`). */
export const INTENT_TOOL = "intent";
export const INTENT_RULE = "phone_intent";

/** Runs another device runs, the ones still running first, then the most
 * recently changed. The phone's own rows are never its to supervise. */
export function supervisedRuns(mirrors: RunMirror[]): RunMirror[] {
  const rank = (m: RunMirror) => (m.status === "running" ? 0 : 1);
  return mirrors
    .filter((m) => !m.here)
    .slice()
    .sort((a, b) => rank(a) - rank(b) || b.updatedAt.localeCompare(a.updatedAt));
}

/** Requests of a run the phone can still act on or should see: open, or
 * decided at the desk, never closed ones. */
export function liveRequests(requests: ApprovalRequest[], runId: string): ApprovalRequest[] {
  return requests.filter(
    (r) => r.runId === runId && (r.status === "open" || r.status === "desk_only"),
  );
}

export function isIntent(request: ApprovalRequest) {
  return request.tool === INTENT_TOOL && request.rule === INTENT_RULE;
}

/** An intent's summary: its sentence, then each file on its own line. */
export function intentParts(summary: string): { sentence: string; files: string[] } {
  const [sentence = "", ...files] = summary.split("\n");
  return { sentence, files: files.filter((f) => f.length > 0) };
}

/** One step of a mirror's digest, as the phone reads it. */
export type DigestStep = {
  n: number;
  tool: string | null;
  files: number;
  names: string[];
  costUsd: number | null;
};

/** The digest's steps, newest first, every field checked: what does not
 * read is left out, never shown half. */
export function digestSteps(steps: unknown): DigestStep[] {
  if (!Array.isArray(steps)) return [];
  const read: DigestStep[] = [];
  for (const raw of steps) {
    if (!raw || typeof raw !== "object") continue;
    const step = raw as Record<string, unknown>;
    if (typeof step.n !== "number") continue;
    read.push({
      n: step.n,
      tool: typeof step.tool === "string" ? step.tool : null,
      files: typeof step.files === "number" ? step.files : 0,
      names: Array.isArray(step.names)
        ? step.names.filter((n): n is string => typeof n === "string")
        : [],
      costUsd: typeof step.cost === "number" ? step.cost : null,
    });
  }
  return read.reverse();
}

/** The files the digest names, each once, newest first. */
export function changedFiles(steps: DigestStep[]): string[] {
  const seen = new Set<string>();
  for (const step of steps) for (const name of step.names) seen.add(name);
  return [...seen];
}

/** Dollars to the cent. */
export function formatUsd(value: number | null | undefined) {
  if (typeof value !== "number" || !Number.isFinite(value)) return "";
  return `$${value.toFixed(2)}`;
}

/**
 * Whether what was dictated is a stop: one of a closed list of words, alone
 * or with a courtesy around it, in the app's six languages. Anything longer
 * is an instruction, never a guessed stop.
 */
const STOP_WORDS = new Set([
  "stop",
  "halt",
  "abort",
  "cancel",
  "arrête",
  "arrete",
  "arrêtez",
  "arretez",
  "stoppe",
  "annule",
  "para",
  "pare",
  "detente",
  "detén",
  "basta",
  "fermati",
  "ferma",
  "stopp",
  "anhalten",
  "abbrechen",
]);
const COURTESY = new Set([
  "please",
  "now",
  "sub",
  "rosa",
  "s'il",
  "te",
  "plaît",
  "plait",
  "vous",
  "maintenant",
  "por",
  "favor",
  "agora",
  "ahora",
  "per",
  "jetzt",
  "bitte",
  "tout",
  "de",
  "suite",
  "ok",
  "okay",
  "hey",
]);

export function isStopUtterance(text: string): boolean {
  const words = text
    .toLowerCase()
    .normalize("NFC")
    .replace(/[.,!?;:"«»()]/g, " ")
    .split(/\s+/)
    .filter(Boolean);
  if (words.length === 0 || words.length > 6) return false;
  const rest = words.filter((w) => !COURTESY.has(w));
  return rest.length >= 1 && rest.length <= 2 && rest.every((w) => STOP_WORDS.has(w));
}
