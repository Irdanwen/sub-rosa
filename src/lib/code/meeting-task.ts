/**
 * A code task born of a meeting note (lot C8.4, ADR-0146), desktop only.
 *
 * The spec is fields, never a string: a model proposes them from the note's
 * transcript (`code_meeting_propose`), the person edits them here, and Rust
 * admits them again and renders the run's first message when the person
 * accepts (`code_meeting_accept`). The chat that starts for it runs in Plan
 * mode on the chosen folder, and Rust binds it to the accepted spec by its
 * print just before the first message goes (`code_meeting_bind`): a refusal
 * stops that message. Nothing here starts a run on its own: the hand-off is
 * made by the person's click and taken once.
 */

import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";

export type MeetingItem = { text: string; turns: number[] };

export type MeetingSpec = {
  title: string;
  decisions: MeetingItem[];
  constraints: MeetingItem[];
  acceptance: MeetingItem[];
  questions: MeetingItem[];
  files: string[];
};

export type MeetingBlock =
  | "title"
  | "decisions"
  | "constraints"
  | "acceptance"
  | "questions"
  | "files";

export type SetAsideWhy =
  | "claims_permission"
  | "copies_the_meeting"
  | "holds_a_secret"
  | "too_long"
  | "too_many"
  | "not_in_the_folder";

export type MeetingSetAside = { block: MeetingBlock; text: string; why: SetAsideWhy };

export type MeetingPassage = {
  fromTurn?: number | null;
  toTurn?: number | null;
  fromMs?: number | null;
  toMs?: number | null;
};

export type MeetingTask = {
  id: string;
  noteId: string;
  folder: string;
  status: "proposed" | "accepted" | "launched";
  proposed: { spec: MeetingSpec; setAside: MeetingSetAside[] };
  accepted?: MeetingSpec | null;
  print?: string | null;
  passage: MeetingPassage;
  model: string;
  promptVersion: string;
  costUsd?: number | null;
  runId?: string | null;
  sessionId?: string | null;
  createdAt: string;
  /** Whether the run is under an OS sandbox on this system. */
  sandboxed: boolean;
};

export type MeetingAccepted = {
  taskId: string;
  folder: string;
  spec: MeetingSpec;
  setAside: MeetingSetAside[];
  prompt: string;
  print: string;
};

export function proposeMeetingSpec(noteId: string, folder: string): Promise<MeetingTask> {
  return invoke<MeetingTask>("code_meeting_propose", { request: { noteId, folder } });
}

export function meetingTaskForNote(noteId: string): Promise<MeetingTask | null> {
  return invoke<MeetingTask | null>("code_meeting_for_note", { request: { noteId } });
}

export function acceptMeetingSpec(taskId: string, spec: MeetingSpec): Promise<MeetingAccepted> {
  return invoke<MeetingAccepted>("code_meeting_accept", { request: { taskId, spec } });
}

export function bindMeetingTask(taskId: string, sessionId: string, print: string): Promise<void> {
  return invoke<void>("code_meeting_bind", { request: { taskId, sessionId, print } });
}

/** What the note hands the chat workspace: the accepted spec's rendered
 * message, its folder and its print. */
export type MeetingHandOff = MeetingAccepted & { title: string };

export const MEETING_HAND_OFF_EVENT = "subrosa:meeting-hand-off";

let pending: MeetingHandOff | null = null;

/** The person's click: the chat workspace takes this hand-off, once. */
export function handOffMeetingTask(handOff: MeetingHandOff): void {
  pending = handOff;
  window.dispatchEvent(new CustomEvent(MEETING_HAND_OFF_EVENT));
}

/** Takes the pending hand-off, which no one can take again. */
export function takeMeetingHandOff(): MeetingHandOff | null {
  const taken = pending;
  pending = null;
  return taken;
}

/** Whether `spec` has anything a plan can start from. */
export function meetingSpecIsEmpty(spec: MeetingSpec): boolean {
  return !spec.decisions.length && !spec.constraints.length && !spec.acceptance.length;
}

/** How the chat workspace sends the hand-off's first message: Rust's
 * rendering, on the hand-off's folder, and NO typed words. Nobody typed it,
 * so nothing the meeting said is recorded as the person's (for the auto
 * mode's judge it is `other`, ADR-0141); the folder is never replaced by
 * the default workspace. */
export function meetingSubmitOptions(handOff: MeetingHandOff) {
  return {
    content: handOff.prompt,
    displayContent: t('Plan the code task "{title}" from a meeting note.', {
      title: handOff.title,
    }),
    titleContent: handOff.title,
    typedContent: "",
    workingDir: handOff.folder,
  };
}
