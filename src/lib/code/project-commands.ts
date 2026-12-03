/**
 * A trusted folder's commands and references (lot C3.3, ADR-0126 addendum
 * "the project's hooks, commands and agents").
 *
 * Rust reads `.claude/`, `.agents/` and `.opencode/` `commands/*.md`, and the
 * `references` of the folder's configuration, only once the person trusts
 * the folder as it is now (`code::trust::granted`). This module asks it,
 * keeps what the chat on screen may use (set by the session bar's trust
 * chip while Code mode is on), offers the commands in the composer's slash
 * menu and the references in its `@` mentions, and turns `/name args` into
 * the prompt Rust prepared. It runs nothing: a command's `!cmd` runs in the
 * sandbox when the turn starts, and Rust decides which files `@path` may
 * include.
 */

import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import type { ComposerMentionItem } from "../agent-mentions";
import { t } from "../i18n";
import profileMark from "./profile-mark.json";

export type ProjectCommandParamType = "string" | "number" | "select" | "file";

export type ProjectCommandParam = {
  key: string;
  inputType: ProjectCommandParamType;
  required: boolean;
  default?: string | null;
  options?: string[] | null;
  description?: string | null;
};

export type ProjectCommand = {
  name: string;
  description: string;
  argumentHint?: string | null;
  source: string;
  params: ProjectCommandParam[];
  agent?: string | null;
  model?: string | null;
  subtask: boolean;
  runs: string[];
  broken?: string | null;
};

export type ProjectCommandList = { trusted: boolean; commands: ProjectCommand[] };

export type ProjectReference = {
  alias: string;
  kind: "path" | "repository";
  root?: string | null;
  source: string;
  ready: boolean;
};

export type ProjectReferenceList = { trusted: boolean; references: ProjectReference[] };

export type ProjectCommandExpansion =
  | {
      status: "ready";
      prompt: string;
      agent?: string | null;
      model?: string | null;
      subtask: boolean;
      pending: number;
    }
  | { status: "ask"; paths: string[]; secret?: string[] };

/** What the composer sends for a message (shared with `AgentWorkspace`). */
export type PreparedComposerSubmission = {
  displayContent: string;
  runtimeContent: string;
  titleContent: string;
  typedMessage: string;
};

/** The sentences Rust answers with when a command cannot be used
 * (`AppError` messages of `code::ext`), so the catalog carries them and
 * `messageFromError` shows them in the person's language. */
export const PROJECT_COMMAND_ERRORS = (): string[] => [
  t("Trust this folder to use its commands."),
  t("This folder has no such command."),
  t("Two files of this folder define this command. Rename one."),
  t("Sub Rosa cannot read this command's file."),
  t("Fill in every required field of this command."),
  t("A field of this command has a value it does not accept."),
  t("Your rules refuse a file this command includes."),
  t("A file this command includes cannot be read."),
  t("The command could not be prepared."),
  t("The reference could not be copied. Check its address and branch."),
];

/** The commands the composer handles itself: a project command never
 * takes their name. */
const BUILTIN_NAMES = new Set(["model", "file", "image", "goal", "council"]);

export function listProjectCommands(folder: string, sessionId?: string) {
  return invoke<ProjectCommandList>("code_project_commands", { request: { folder, sessionId } });
}

export function expandProjectCommand(request: {
  folder: string;
  sessionId: string;
  name: string;
  arguments: string;
  params: Record<string, string>;
  approvedPaths: string[];
}) {
  return invoke<ProjectCommandExpansion>("code_project_command_expand", { request });
}

export function listProjectReferences(folder: string) {
  return invoke<ProjectReferenceList>("code_references_list", { request: { folder } });
}

export function syncProjectReferences(folder: string, sessionId?: string) {
  return invoke<ProjectReferenceList>("code_references_sync", { request: { folder, sessionId } });
}

// What the chat on screen may use: one folder, one chat, at a time.
type Snapshot = {
  folder: string;
  sessionId: string;
  commands: ProjectCommand[];
  references: ProjectReference[];
};

const EMPTY: Snapshot = { folder: "", sessionId: "", commands: [], references: [] };
let snapshot: Snapshot = EMPTY;
let loading = 0;
// The load a chat not started yet made (no session): only that one is its
// own to release.
let draftLoad = -1;
const listeners = new Set<() => void>();

function publish(next: Snapshot) {
  snapshot = next;
  for (const listener of listeners) listener();
}

export function subscribeProjectFiles(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function projectFilesSnapshot(): Snapshot {
  return snapshot;
}

export function useProjectFiles(): Snapshot {
  return useSyncExternalStore(subscribeProjectFiles, projectFilesSnapshot);
}

/**
 * Loads what `folder` brings for chat `sessionId`: only when the folder is
 * trusted (`trusted`), else nothing. A chat not started yet has no session:
 * `sessionId` is then empty and the folder's commands are offered all the
 * same (L18); the first message creates the chat, whose own load replaces
 * this one. Never fails: a list Rust cannot give
 * (another platform, an error) is an empty one.
 */
export async function loadProjectFiles(
  folder: string,
  sessionId: string,
  trusted: boolean,
): Promise<void> {
  const ticket = ++loading;
  draftLoad = sessionId ? -1 : ticket;
  if (!folder || !trusted) {
    publish(EMPTY);
    return;
  }
  const [commands, listed] = await Promise.all([
    listProjectCommands(folder, sessionId).catch(() => null),
    listProjectReferences(folder).catch(() => null),
  ]);
  // A repository the trusted folder names is copied once, read-only, into
  // the app's cache.
  const missing = listed?.references?.some(
    (reference) => reference.kind === "repository" && !reference.ready,
  );
  const references = missing
    ? await syncProjectReferences(folder, sessionId).catch(() => listed)
    : listed;
  if (ticket !== loading) return;
  publish({
    folder,
    sessionId,
    commands: commands?.trusted && Array.isArray(commands.commands) ? commands.commands : [],
    references:
      references?.trusted && Array.isArray(references.references) ? references.references : [],
  });
}

/** Forgets what a chat not started yet loaded, and only that: once a chat's
 * own load took its place, it is left alone. */
export function releaseDraftProjectFiles(): void {
  if (draftLoad !== loading) return;
  clearProjectFiles();
}

/** Forgets what was loaded (Code mode off, another chat). */
export function clearProjectFiles(): void {
  loading += 1;
  publish(EMPTY);
}

/** The commands whose name starts with `query`, for the slash menu. */
export function matchProjectCommands(query: string): ProjectCommand[] {
  const needle = query.trim().toLowerCase();
  return snapshot.commands.filter(
    (command) => !BUILTIN_NAMES.has(command.name) && command.name.toLowerCase().startsWith(needle),
  );
}

/** `/name args` when `name` is exactly one of the folder's commands (never
 * a command the composer handles itself). */
export function parseProjectCommand(
  message: string,
  commands: ProjectCommand[] = snapshot.commands,
): { command: ProjectCommand; argument: string } | null {
  const match = /^\/([A-Za-z0-9_.:-]+)(?:\s+([\s\S]*))?$/.exec(message.trim());
  if (!match || BUILTIN_NAMES.has(match[1].toLowerCase())) return null;
  const command = commands.find((candidate) => candidate.name === match[1]);
  return command ? { command, argument: match[2]?.trim() ?? "" } : null;
}

/** Takes `key=value` (or `key="a b"`) out of `argument` for each declared
 * parameter; what is left is `$ARGUMENTS`. */
export function inlineParams(
  argument: string,
  params: ProjectCommandParam[],
): { rest: string; values: Record<string, string> } {
  const keys = new Set(params.map((param) => param.key));
  const values: Record<string, string> = {};
  const rest = argument.replace(
    /(^|\s)([A-Za-z_][\w-]*)=(?:"([^"]*)"|'([^']*)'|(\S*))/g,
    (whole, lead: string, key: string, double?: string, single?: string, bare?: string) => {
      if (!keys.has(key)) return whole;
      values[key] = double ?? single ?? bare ?? "";
      return lead;
    },
  );
  return { rest: rest.replace(/\s+/g, " ").trim(), values };
}

/** The value a parameter has before the form: given inline, else its
 * default. */
export function initialValues(
  params: ProjectCommandParam[],
  given: Record<string, string>,
): Record<string, string> {
  const values: Record<string, string> = {};
  for (const param of params) {
    values[param.key] = given[param.key] ?? param.default ?? "";
  }
  return values;
}

/** Why a value is not accepted, or null. */
export function paramProblem(param: ProjectCommandParam, value: string): string | null {
  const text = value.trim();
  if (!text) return param.required ? t("Fill in this field.") : null;
  if (param.inputType === "number" && !Number.isFinite(Number(text))) {
    return t("Enter a number.");
  }
  if (param.inputType === "select" && !(param.options ?? []).includes(text)) {
    return t("Choose one of the options.");
  }
  return null;
}

/** Whether the form must open: a required value is missing or invalid. */
export function needsForm(params: ProjectCommandParam[], values: Record<string, string>): boolean {
  return params.some((param) => paramProblem(param, values[param.key] ?? "") !== null);
}

// What the composer asks the person while a command is prepared: its form,
// or the files out of the folder it includes. Shown by `ProjectCommandDialogs`.
export type ProjectCommandRequest =
  | {
      kind: "form";
      command: ProjectCommand;
      values: Record<string, string>;
      resolve: (values: Record<string, string> | null) => void;
    }
  | {
      kind: "ask";
      command: ProjectCommand;
      paths: string[];
      /** The environment files among them: their content goes to the model. */
      secret: string[];
      resolve: (ok: boolean) => void;
    };

let request: ProjectCommandRequest | null = null;
const requestListeners = new Set<() => void>();

function setRequest(next: ProjectCommandRequest | null) {
  request = next;
  for (const listener of requestListeners) listener();
}

/** What the composer asks the person now, if anything. */
export function currentProjectCommandRequest(): ProjectCommandRequest | null {
  return request;
}

export function useProjectCommandRequest(): ProjectCommandRequest | null {
  return useSyncExternalStore((listener) => {
    requestListeners.add(listener);
    return () => {
      requestListeners.delete(listener);
    };
  }, currentProjectCommandRequest);
}

function askForm(command: ProjectCommand, values: Record<string, string>) {
  return new Promise<Record<string, string> | null>((resolve) => {
    setRequest({
      kind: "form",
      command,
      values,
      resolve: (answer) => {
        setRequest(null);
        resolve(answer);
      },
    });
  });
}

function askPaths(command: ProjectCommand, paths: string[], secret: string[]) {
  return new Promise<boolean>((resolve) => {
    setRequest({
      kind: "ask",
      command,
      paths,
      secret,
      resolve: (ok) => {
        setRequest(null);
        resolve(ok);
      },
    });
  });
}

/** The most times a command asks about files out of the folder before it
 * gives up (the second answer covers what the first did not name). */
const MAX_ASKS = 2;

/**
 * `message` as a project command: null when it is not one. Opens the
 * command's form when a required value is missing, asks the person about
 * the files out of the folder it includes, and returns what to send:
 * the person's own words shown, the prepared prompt sent (`decorate` adds
 * the attachments and mentions to both). Throws, with a sentence for the
 * person, when it cannot be sent.
 */
export async function projectCommandSubmission(
  message: string,
  decorate: (text: string) => string = (text) => text,
): Promise<PreparedComposerSubmission | null> {
  const { folder, sessionId } = snapshot;
  // A chat not started yet has a folder and no session (L18).
  const parsed = folder ? parseProjectCommand(message) : null;
  if (!parsed) return null;
  const { command, argument } = parsed;
  if (command.broken) throw new Error(t("Sub Rosa cannot read this command's file."));
  const inline = inlineParams(argument, command.params);
  let values = initialValues(command.params, inline.values);
  if (needsForm(command.params, values)) {
    const answered = await askForm(command, values);
    if (!answered) {
      throw new Error(t("You cancelled the command. Your message is still in the composer."));
    }
    values = answered;
  }
  let approvedPaths: string[] = [];
  for (let attempt = 0; ; attempt += 1) {
    const expansion = await expandProjectCommand({
      folder,
      sessionId,
      name: command.name,
      arguments: inline.rest,
      params: values,
      approvedPaths,
    });
    if (expansion.status === "ready") {
      return {
        displayContent: decorate(message),
        // The app already wrote the delegation (`agent`, `subtask`) into
        // the prompt, which must reach the runtime whole: its programs run
        // when a message carries it.
        runtimeContent: decorate(expansion.prompt),
        titleContent: message,
        typedMessage: message,
      };
    }
    if (
      attempt >= MAX_ASKS ||
      !(await askPaths(command, expansion.paths, expansion.secret ?? []))
    ) {
      throw new Error(t("The command was not sent: it includes files you did not allow."));
    }
    approvedPaths = [...new Set([...approvedPaths, ...expansion.paths])];
  }
}

/** The references the `@` palette offers for `query`: `@alias/` for each
 * one ready, and `@alias/path` as a file under it. */
export function referenceMentionItems(query: string): ComposerMentionItem[] {
  const needle = query.trim();
  const items: ComposerMentionItem[] = [];
  for (const reference of snapshot.references) {
    const root = reference.root;
    if (!reference.ready || !root) continue;
    const prefix = `${reference.alias}/`;
    if (needle.startsWith(prefix) && needle.length > prefix.length) {
      const rest = needle.slice(prefix.length).replace(/^\/+/, "");
      if (rest.split("/").includes("..")) continue;
      items.push({
        kind: "file",
        label: needle,
        detail: t("Reference {alias}, read only", { alias: reference.alias }),
        path: `${root.replace(/\/+$/, "")}/${rest}`,
      });
    } else if (!needle || prefix.toLowerCase().startsWith(needle.toLowerCase())) {
      items.push({
        kind: "folder",
        label: prefix,
        detail: t("Reference {alias}, read only", { alias: reference.alias }),
        path: root,
      });
    }
  }
  return items;
}

/** The grammar of a delegation profile's mark: the app's one source, read
 * by the plugin too (`profile_mark.json` beside it). */
const PROFILE_MARK = new RegExp(profileMark.mark);
const PROFILE_PREFIX = new RegExp(profileMark.prefix, "i");

/** A profile named at the start of a delegated agent's goal
 * (`[profile: explore]`), and the goal without it. A goal that starts like
 * a mark and does not read as one is `explore`, as the plugin holds it. */
export function profileOfGoal(goal: string | undefined): { profile?: string; goal?: string } {
  if (!goal) return {};
  const match = PROFILE_MARK.exec(goal);
  if (match) {
    return { profile: match[1], goal: goal.slice(match[0].length).trim() || undefined };
  }
  if (PROFILE_PREFIX.test(goal)) return { profile: "explore", goal };
  return { goal };
}
