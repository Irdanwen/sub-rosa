/**
 * Project trust (lot C3.2, ADR-0126 addendum "project trust"): what a working
 * folder brings that can run something or steer the assistant, listed by Rust
 * without running anything (`src-tauri/src/code/trust/`), and the person's
 * answer, tied to a fingerprint of that content. A changed fingerprint asks
 * again. This module asks Rust and words the card; it decides nothing.
 */

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { t } from "../i18n";

export type ProjectTrustState = "unknown" | "trusted" | "read_only" | "changed" | "incomplete";

export type ProjectTrustKind =
  | "instructions"
  | "rules"
  | "hooks"
  | "settings"
  | "command"
  | "agent"
  | "skill"
  | "plugin"
  | "mcp"
  | "external_import"
  | "git_hook"
  | "git_config"
  | "git_elsewhere"
  | "environment"
  | "other";

export type ProjectTrustEntry =
  | "file"
  | "folder"
  | "link"
  | "too_large"
  | "not_a_file"
  | "unreadable"
  | "named";

export type ProjectTrustItem = {
  kind: ProjectTrustKind;
  path: string;
  entry: ProjectTrustEntry;
  details: string[];
  /** The project's rules allow everything somewhere. */
  broad?: boolean;
};

export type ProjectTrustStatus = {
  folder: string;
  state: ProjectTrustState;
  answered_at?: string | null;
  inventory: {
    items: ProjectTrustItem[];
    fingerprint: string;
    incomplete?: string | null;
  };
};

export function projectTrustStatus(folder: string): Promise<ProjectTrustStatus> {
  return invoke<ProjectTrustStatus>("code_project_trust_status", { request: { folder } });
}

/** The person's answer, from chat `sessionId`, for the card that showed
 * `fingerprint`. Rust refuses it when the folder changed since, or when it
 * is not that chat's Code mode folder. */
export function decideProjectTrust(
  folder: string,
  fingerprint: string,
  choice: "trusted" | "read_only",
  sessionId: string,
): Promise<ProjectTrustStatus> {
  return invoke<ProjectTrustStatus>("code_project_trust_decide", {
    request: { folder, fingerprint, choice, sessionId },
  }).then((status) => {
    // Every view of a folder's trust reads it again: an answer given on an
    // approval card shows in the session bar too.
    for (const listener of decided) listener();
    return status;
  });
}

const decided = new Set<() => void>();

/** The chat whose Code mode folder is on screen, as the app recorded it
 * (`code_review_status`): the only folder an approval card may offer to
 * trust, and the chat Rust checks it against. Never a path from a card. */
export type TrustTarget = { sessionId: string; folder: string };

let target: TrustTarget | null = null;
const targetListeners = new Set<() => void>();

/** Set by the session bar's trust chip while Code mode is on. */
export function setTrustTarget(next: TrustTarget | null): void {
  target = next;
  for (const listener of targetListeners) listener();
}

export function useTrustTarget(): TrustTarget | null {
  return useSyncExternalStore(
    (listener) => {
      targetListeners.add(listener);
      return () => {
        targetListeners.delete(listener);
      };
    },
    () => target,
  );
}

/** How many details an item shows before the rest is folded (never
 * hidden: the full list unfolds). */
export const DETAILS_SHOWN = 6;

/** `text` with every control or format character (line breaks,
 * bidirectional overrides, zero-width characters) written as its code
 * point, so the card shows what will run and nothing reads otherwise. Rust
 * already refuses trust for an inventory that holds one. */
export function visible(text: string): string {
  return text.replace(
    /[\p{Cc}\p{Cf}\u2028\u2029]/gu,
    (c) => `\\u{${(c.codePointAt(0) ?? 0).toString(16).toUpperCase()}}`,
  );
}

/** The sentences the inventory writes itself (`code::trust::inventory`,
 * `UNWATCHED`, `SCRIPT_NAMED`, `SCRIPT_MISSING`, and each reference), said
 * in the person's language; null for a detail read from the folder (a
 * command, a path), shown as written. */
export function detailSentence(detail: string): string | null {
  switch (detail) {
    case "this command can run files the app does not watch":
      return t("This command can run files the app does not watch.");
    case "named by a hook or a command: watched; what it loads in turn is not":
      return t("This file is watched. What it loads in turn is not.");
    case "words of its commands that name no file of the folder yet: a file that appears under one asks again":
      return t(
        "Words of its commands that name no file of this folder yet: a file that appears under one asks you again.",
      );
    default:
      break;
  }
  const copied = /^reference (\S+): copied from (\S+) \((.*)\) once trusted$/.exec(detail);
  if (copied) {
    return t("Reference {alias}: copied from {host} ({source}) once you trust this folder.", {
      alias: copied[1],
      host: copied[2],
      source: copied[3],
    });
  }
  const folder = /^reference (\S+): the folder (.*)$/.exec(detail);
  if (folder) {
    return t("Reference {alias}: the folder {path}, read only.", {
      alias: folder[1],
      path: folder[2],
    });
  }
  return null;
}

/** Whether a detail of the project's rules allows everything. */
export function isBroadRule(detail: string): boolean {
  const match = /^allow (\S+) "(.*)"$/.exec(detail);
  if (!match) return false;
  return match[1] === "*" || /^[*? ]*$/.test(match[2]);
}

/** Whether the card asks for an answer. */
export function needsAnswer(state: ProjectTrustState): boolean {
  return state === "unknown" || state === "changed";
}

/** The folder's trust, read again whenever `active` turns on or the folder
 * changes. Never fails: a status that cannot be read is no status. */
export function useProjectTrust(folder: string, active: boolean) {
  const [status, setStatus] = useState<ProjectTrustStatus | null>(null);
  const refresh = useCallback(() => {
    if (!active) {
      setStatus(null);
      return;
    }
    void projectTrustStatus(folder)
      .then(setStatus)
      .catch(() => setStatus(null));
  }, [folder, active]);
  useEffect(() => {
    refresh();
    decided.add(refresh);
    return () => {
      decided.delete(refresh);
    };
  }, [refresh]);
  return { status, setStatus, refresh };
}

/** What a kind of item is, in a few words. */
export function itemTitle(kind: ProjectTrustKind): string {
  switch (kind) {
    case "instructions":
      return t("Instructions for the assistant");
    case "rules":
      return t("Rules for what the assistant may run");
    case "hooks":
      return t("Hooks");
    case "settings":
      return t("Settings for coding tools");
    case "command":
      return t("Command");
    case "agent":
      return t("Agent");
    case "skill":
      return t("Skill");
    case "plugin":
      return t("Plugin");
    case "mcp":
      return t("Tool servers (MCP)");
    case "external_import":
      return t("File outside this folder");
    case "git_hook":
      return t("Git hook");
    case "git_config":
      return t("Git settings that run programs");
    case "git_elsewhere":
      return t("Git repository stored elsewhere");
    case "environment":
      return t("Folder environment script");
    default:
      return t("Other file for coding tools");
  }
}

/** What the item can do once the folder is trusted, said as it is today. */
export function itemEffect(kind: ProjectTrustKind): string {
  switch (kind) {
    case "instructions":
      return t(
        "The assistant reads it as project instructions. Until you trust the folder, it is told they are not approved by you.",
      );
    case "rules":
      return t(
        "Decides what the assistant may run without asking, after your own rules. Read only once you trust the folder.",
      );
    case "hooks":
      return t(
        "Runs commands at five moments of a run, in the sandbox, only in a trusted folder. The files its commands name are watched; what they load in turn is not. A hook can refuse a call or ask you about it, never allow one your rules hold back.",
      );
    case "command":
      return t(
        "A command you can call from the chat's slash menu, only in a trusted folder. The commands it names run in the sandbox when the turn starts.",
      );
    case "agent":
      return t(
        "A profile the assistant can hand work to, with its own instructions and tools, only in a trusted folder.",
      );
    case "skill":
      return t(
        "Instructions and scripts the assistant could load. Sub Rosa does not load them yet.",
      );
    case "plugin":
      return t("Code another coding tool runs. Sub Rosa never runs it.");
    case "mcp":
      return t(
        "Starts programs or connects to servers that give the assistant tools. Sub Rosa does not start them yet; when it does, only in a trusted folder.",
      );
    case "external_import":
      return t(
        "An instruction file asks to include this file from outside the folder. Sub Rosa never reads it.",
      );
    case "git_hook":
      return t(
        "Git runs it when you or the assistant commit, check out or push. Sub Rosa's own git never runs it.",
      );
    case "git_config":
      return t("Git runs these programs during some commands. Sub Rosa's own git never runs them.");
    case "git_elsewhere":
      return t("Its hooks and settings are outside this folder and are not listed here.");
    case "environment":
      return t(
        "A tool like direnv runs it in your shell when you enter the folder. Sub Rosa never runs it, and its content is not shown.",
      );
    case "settings":
      return t("Read by other coding tools. Sub Rosa does not use it.");
    default:
      return t("Read by other coding tools. Sub Rosa does not use it.");
  }
}

/** A note on what the item is on the disk, when it is not a plain file. */
export function entryNote(entry: ProjectTrustEntry): string | null {
  switch (entry) {
    case "link":
      return t("A link: Sub Rosa does not follow it.");
    case "too_large":
      return t("Too large for Sub Rosa to check.");
    case "not_a_file":
      return t("Not a regular file: Sub Rosa does not open it.");
    case "unreadable":
      return t("Sub Rosa could not read it.");
    default:
      return null;
  }
}
