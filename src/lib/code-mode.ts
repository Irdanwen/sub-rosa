/**
 * Code mode (ADR-0090), desktop only: a chat with a working folder (ADR-0014)
 * whose file changes are reviewed one by one, each kept or reverted. Rust
 * holds the record of where the folder started (`src-tauri/src/code_review/`)
 * and is the only thing that touches the folder; this module asks it and
 * tells the agent, with each message, that it is working on code there.
 * What the agent is told comes from Rust (`src-tauri/src/code/prompts/`), the
 * source the code CLI reads too, for the model that answers the message.
 */

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import untrustedNote from "../../src-tauri/src/code/prompts/untrusted.md?raw";
import { codeRunMode, PLAN_MODE_NOTE } from "./code/modes";
import { messageFromError } from "./errors";
import { t } from "./i18n";

/** Why a folder's repository is not read, when the app refused it. */
export type RepositoryNotice = "unsafe_layout" | "reftable";

export type CodeReviewStatus = {
  active: boolean;
  folder?: string | null;
  base?: "git" | "snapshot" | null;
  startedAt?: string | null;
  repositoryNotice?: RepositoryNotice | null;
  /** The chat is a branch of the chat whose Code mode this is: turning the
   * mode off from it stops that chat's run (ADR-0153). */
  fromFork?: boolean;
};

/** The one line the review and the council show when the folder's
 * repository was refused and the comparison fell back to the files. */
export function repositoryNoticeText(notice: RepositoryNotice | null | undefined): string | null {
  if (notice === "reftable") {
    return t(
      "This repository keeps its references in a format Sub Rosa does not read, so changes are compared with a copy of the folder instead of git.",
    );
  }
  if (notice === "unsafe_layout") {
    return t(
      "This folder's git repository points outside the folder, so Sub Rosa does not read it: changes are compared with a copy of the folder instead.",
    );
  }
  return null;
}

export type FileChange = {
  path: string;
  status: "added" | "modified" | "deleted";
  /** Unified diff; absent for a binary file. */
  diff?: string | null;
  additions: number;
  deletions: number;
  binary: boolean;
  revertible: boolean;
  truncated: boolean;
  /** Why it cannot be reverted here, when that is not a missing copy. */
  notRevertible?: "filtered" | "too_large" | "git_too_old" | null;
  /** A secret file (`.env`, a key...): named, its content never shown. */
  sensitive?: boolean;
  /** Code that runs on the person's side, outside the sandbox (`.envrc`, a
   * git hook, git's own folder): shown at the highest risk. */
  runs?: boolean;
  /** Lines of each side inside a string literal that spans lines, read by
   * Rust from the whole file. Absent: unknown, so never shape only. */
  multilineStrings?: { old: [number, number][]; new: [number, number][] } | null;
};

export type CodeReviewChanges = {
  status: CodeReviewStatus;
  changes: FileChange[];
  truncated: boolean;
  /** The attributes files differ from the commit the review started on. */
  attributesChanged?: boolean;
  /** What the snapshot of the folder now could not record, and why. */
  leftOut?: CodeReviewLeftOut[];
  /** The person's global git settings could not be read in full. */
  globalConfigUnread?: boolean;
  /** Repositories nested in the folder: nothing inside them is compared. */
  nestedRepositories?: string[];
  /** Git repositories that appeared during the run, not reviewed yet, each
   * with the identity seen (keeping it keeps that one only). */
  appearedRepositories?: AppearedRepository[];
  /** The folder could not be checked for them. */
  repositoriesUnchecked?: boolean;
};

export type AppearedRepository = { path: string; identity: string };

export type CodeReviewLeftOut = {
  path: string;
  why:
    | "whole"
    | "over_cap"
    | "not_added"
    | "large"
    | "complained"
    | "nested"
    | "inside_git"
    | "git_moved"
    | "git_changed"
    | "git_unverified"
    | "git_moved_new"
    | "git_print_cut"
    | "git_gone"
    | "repo_moved"
    | "discard_stopped"
    | "failed"
    | "more"
    | "set_aside";
};

export const CODE_MODE_CHANGED_EVENT = "subrosa:code-mode-changed";
const CONTEXT_MARKER = "--- Attached Context ---";

function changed(sessionId: string) {
  window.dispatchEvent(new CustomEvent(CODE_MODE_CHANGED_EVENT, { detail: sessionId }));
}

/* The chats whose Code mode start has taken longer than a moment: its
 * first step hashes the folder (tens of seconds on a large one), and that
 * chat's composer says so rather than waiting in silence. A new chat has no
 * id in its composer yet, so a start made for it (from the draft) is shown
 * by the new-chat composer. */
const PREPARING_AFTER_MS = 3000;
const preparing = new Map<string, { fromDraft: boolean }>();
let preparingVersion = 0;
const preparingListeners = new Set<() => void>();

function preparingChanged() {
  preparingVersion += 1;
  for (const listener of preparingListeners) listener();
}

/** Whether this chat's Code mode is still being prepared after a moment
 * (`chatId` absent: the new chat about to start). */
export function useCodeModePreparing(chatId?: string | null): boolean {
  useSyncExternalStore(
    (listener) => {
      preparingListeners.add(listener);
      return () => preparingListeners.delete(listener);
    },
    () => preparingVersion,
  );
  if (chatId) return preparing.has(chatId);
  return [...preparing.values()].some((entry) => entry.fromDraft);
}

export async function startCodeMode(
  sessionId: string,
  folder: string,
  options: { fromDraft?: boolean; mode?: "plan" | "build" } = {},
): Promise<CodeReviewStatus> {
  const slow = setTimeout(() => {
    preparing.set(sessionId, { fromDraft: Boolean(options.fromDraft) });
    preparingChanged();
  }, PREPARING_AFTER_MS);
  try {
    const status = await invoke<CodeReviewStatus>("code_review_start", {
      request: { sessionId, folder, mode: options.mode ?? null },
    });
    changed(sessionId);
    return status;
  } finally {
    clearTimeout(slow);
    if (preparing.delete(sessionId)) preparingChanged();
  }
}

/** Turns Code mode off. The record goes; the folder is left as it is. */
export async function stopCodeMode(sessionId: string): Promise<void> {
  await invoke<void>("code_review_stop", { request: { sessionId } });
  changed(sessionId);
}

/** The chat's Code mode. With `follow`, the app also follows the chat's run
 * (its watcher and its steps): asked only before a message is sent, so a
 * chat merely shown costs nothing. */
export function codeModeStatus(
  sessionId: string,
  options: { follow?: boolean } = {},
): Promise<CodeReviewStatus> {
  const request = options.follow ? { sessionId, follow: true } : { sessionId };
  return invoke<CodeReviewStatus>("code_review_status", { request });
}

/** A chat's turn ended, completed, failed or interrupted: the app ends any
 * call of it the step timeline still holds open (the runtime reports only a
 * turn that completed with an answer). Fire and forget: it never fails a
 * turn. */
export function codeTurnEnded(sessionId: string): void {
  void invoke<void>("code_timeline_turn_ended", { request: { sessionId } }).catch(() => {
    // No run follows the chat, or the app is closing: nothing to end.
  });
}

export function codeReviewChanges(sessionId: string): Promise<CodeReviewChanges> {
  return invoke<CodeReviewChanges>("code_review_changes", { request: { sessionId } });
}

export function keepChange(sessionId: string, path: string): Promise<void> {
  return invoke<void>("code_review_keep", { request: { sessionId, path } });
}

/** Keeps a git repository that appeared during the run, once the person
 * confirmed it (the review asks twice). */
export function keepRepository(sessionId: string, found: AppearedRepository): Promise<void> {
  return invoke<void>("code_review_keep_repository", {
    request: { sessionId, path: found.path, identity: found.identity, confirmed: true },
  });
}

export function revertChange(sessionId: string, path: string): Promise<void> {
  return invoke<void>("code_review_revert", { request: { sessionId, path } });
}

/** The session's Code mode, kept current across the components showing it. */
export function useCodeMode(sessionId: string | null | undefined) {
  const [status, setStatus] = useState<CodeReviewStatus>({ active: false });
  const refresh = useCallback(() => {
    if (!sessionId) {
      setStatus({ active: false });
      return;
    }
    void codeModeStatus(sessionId)
      .then(setStatus)
      .catch(() => setStatus({ active: false }));
  }, [sessionId]);
  useEffect(() => {
    refresh();
    const onChange = (event: Event) => {
      if ((event as CustomEvent<string>).detail === sessionId) refresh();
    };
    window.addEventListener(CODE_MODE_CHANGED_EVENT, onChange);
    return () => window.removeEventListener(CODE_MODE_CHANGED_EVENT, onChange);
  }, [refresh, sessionId]);
  return { status, refresh };
}

/** The version of the Code mode prompt; equal to `CODE_PROMPT_VERSION` in
 * `src-tauri/src/code/prompts/mod.rs` (tested). */
export const CODE_PROMPT_VERSION = "code-prompt-v10";

/** What `code_prompt_block` answers: the block, and what it was built for. */
export type CodePrompt = {
  block: string;
  model: string;
  family: string;
  editFormat: "v4a" | "replace";
  version: string;
};

/** What the agent is told with a message of a chat in Code mode on `folder`:
 * the notes for the model that answers it (the session's, or the chat
 * default for a chat not created yet). Model instructions, not copy a person
 * reads. */
export function codeModeBlock(folder: string, sessionId?: string | null): Promise<CodePrompt> {
  return invoke<CodePrompt>("code_prompt_block", {
    request: { sessionId: sessionId ?? null, folder },
  });
}

/** The note on a folder's instruction files when the block itself cannot be
 * had: Rust's own text (`code::trust::fallback_note`), added anyway so a
 * failure never removes it (lot C3.2, failing closed). Model instructions,
 * not copy a person reads. */
export const UNTRUSTED_FALLBACK = untrustedNote.trim().replace("{files}", "none at its top");

function withBlock(text: string, block: string): string {
  const separator = text.includes(CONTEXT_MARKER) ? "\n\n" : `\n\n${CONTEXT_MARKER}\n\n`;
  return `${text}${separator}${block}`;
}

/** What the person typed for each turn the window submitted, by session
 * and by the turn's text (C8.1 pass 5, N1'): asking again or regenerating
 * a turn takes back these words, never the turn's whole text. Bounded; a
 * turn not found has no typed words (no `<person>`). */
const typedTurns = new Map<string, string>();
const MAX_TYPED_TURNS = 200;

function turnKey(sessionId: string, text: string): string {
  return `${sessionId}\u0000${text.split(CONTEXT_MARKER)[0].trim()}`;
}

/** Records what the person typed for a turn whose text is `text`. */
export function rememberTypedTurn(sessionId: string, text: string, typed: string): void {
  if (!typed.trim()) return;
  typedTurns.delete(turnKey(sessionId, text));
  typedTurns.set(turnKey(sessionId, text), typed);
  while (typedTurns.size > MAX_TYPED_TURNS) {
    const oldest = typedTurns.keys().next().value;
    if (oldest === undefined) break;
    typedTurns.delete(oldest);
  }
}

/** What the person typed for the turn whose text is `text`, as recorded
 * when it was first sent; empty when no typed words were recorded (the
 * turn is then nobody's: no `<person>`). */
export function typedForTurn(sessionId: string, text: string): string {
  return typedTurns.get(turnKey(sessionId, text)) ?? "";
}

/** Records, for the chat's code run, what the person typed (`typed`, the
 * only words Auto's judge reads as theirs) and what the window submits for
 * it (`text`: a command's expansion, an included file, a skill), C8.1
 * passes 2 and 3. */
export function codeAutoPersonSaid(sessionId: string, text: string, typed: string): Promise<void> {
  return invoke<void>("code_auto_person_said", { request: { sessionId, text, typed } });
}

/** Adds the Code mode block to a message when the chat is in Code mode on
 * the folder it works in. Never fails a send. */
export async function withCodeContext(
  text: string,
  sessionId?: string | null,
  workingDir?: string | null,
  typed?: string,
): Promise<string> {
  if (!sessionId || !workingDir) return text;
  let status: CodeReviewStatus;
  try {
    status = await codeModeStatus(sessionId, { follow: true });
  } catch {
    // Whether the chat is in Code mode cannot be told: it is not.
    return text;
  }
  if (!status.active || status.folder !== workingDir) return text;
  // What the person typed, recorded by the app before the turn is sent: the
  // auto mode reads the person's words from this record alone, never from
  // the turn the runtime delivers (C8.1 pass 2, D1). Never fails a send.
  // A turn nobody typed (a retake, a council's mandate, a shortcut) has no
  // typed words: never the whole text as the person's (pass 5, N1').
  rememberTypedTurn(sessionId, text, typed ?? "");
  await codeAutoPersonSaid(sessionId, text, typed ?? "").catch(() => undefined);
  try {
    const prompt = await codeModeBlock(workingDir, sessionId);
    // Plan mode (lot C2.5): the assistant is told, and Rust enforces it.
    const mode = await codeRunMode(sessionId).catch(() => null);
    const block = mode?.mode === "plan" ? `${prompt.block}\n\n${PLAN_MODE_NOTE}` : prompt.block;
    return withBlock(text, block);
  } catch {
    // Failing closed: in Code mode, the note on the folder's instruction
    // files goes even when the block could not be had.
    return withBlock(text, UNTRUSTED_FALLBACK);
  }
}

/* ------------------------------------------------------------------ *
 * Code mode chosen before a chat exists
 *
 * A new chat has no session id until its first message creates one, and the
 * record of where the folder started is filed under that id. So the choice
 * made in the new-chat composer is held here, for the folder it was made on,
 * and taken up the moment the session exists, before the first message
 * reaches the agent: the start is recorded before anything can change.
 * ------------------------------------------------------------------ */

let draftFolder: string | null = null;
/** Whether the chat about to start begins in Plan (audit P2, M-4): its run
 * is created in Plan, so the first call is already held to reading. */
let draftPlan = false;
const draftListeners = new Set<() => void>();

function draftChanged() {
  for (const listener of draftListeners) listener();
}

/** Turns Code mode on (a folder) or off (null) for the chat about to start. */
export function setCodeModeDraft(folder: string | null): void {
  if (draftFolder === folder) return;
  draftFolder = folder;
  if (!folder) draftPlan = false;
  draftChanged();
}

/** Starts the new chat's run in Plan (true) or Build (false). */
export function setCodeModeDraftPlan(plan: boolean): void {
  if (draftPlan === plan) return;
  draftPlan = plan;
  draftChanged();
}

/** Whether the new chat starts in Plan, kept current. */
export function useCodeModeDraftPlan(): boolean {
  return useSyncExternalStore(
    (listener) => {
      draftListeners.add(listener);
      return () => draftListeners.delete(listener);
    },
    () => draftPlan,
  );
}

/** Whether the new chat will start in Code mode on `folder`. */
export function codeModeDraftFor(folder: string | null | undefined): boolean {
  return Boolean(folder) && draftFolder === folder;
}

/** The folder the new chat will start Code mode on, kept current. */
export function useCodeModeDraft(): string | null {
  return useSyncExternalStore(
    (listener) => {
      draftListeners.add(listener);
      return () => draftListeners.delete(listener);
    },
    () => draftFolder,
  );
}

/** The first message of a new chat, with the Code mode block when the chat
 * starts in Code mode on its folder. Never fails a send. */
export async function withCodeDraftContext(text: string, folder?: string | null): Promise<string> {
  if (!folder || !codeModeDraftFor(folder)) return text;
  try {
    const prompt = await codeModeBlock(folder);
    return withBlock(text, draftPlan ? `${prompt.block}\n\n${PLAN_MODE_NOTE}` : prompt.block);
  } catch {
    return withBlock(text, UNTRUSTED_FALLBACK);
  }
}

/** Why the last chat that should have started in Code mode did not, by
 * session, for the session bar's button to say. */
const draftFailures = new Map<string, string>();

export function codeModeStartFailure(sessionId: string): string | undefined {
  return draftFailures.get(sessionId);
}

/**
 * The new chat's session now exists: records where its folder starts when
 * Code mode was chosen for that folder, then clears the choice (the next new
 * chat starts without it). Never fails a send; a refusal is kept for the
 * session bar's Code button, which stays off.
 */
export async function adoptCodeModeDraft(
  sessionId: string,
  folder: string | null | undefined,
): Promise<void> {
  const chosen = codeModeDraftFor(folder);
  const mode = draftPlan ? "plan" : "build";
  setCodeModeDraft(null);
  if (!chosen || !folder) return;
  try {
    await startCodeMode(sessionId, folder, { fromDraft: true, mode });
  } catch (cause) {
    draftFailures.set(sessionId, messageFromError(cause));
    changed(sessionId);
  }
}

/** One line of a unified diff, for colouring. */
export function diffLineKind(line: string): "add" | "remove" | "hunk" | "header" | "context" {
  if (line.startsWith("+++") || line.startsWith("---")) return "header";
  if (line.startsWith("@@")) return "hunk";
  if (line.startsWith("+")) return "add";
  if (line.startsWith("-")) return "remove";
  return "context";
}
