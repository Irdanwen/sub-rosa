/**
 * Code mode's git panel (lots C5.1 and C5.2): the person's repository, read
 * and written by the app at their request (Rust, `code::git_panel`), and its
 * pull requests through the GitHub connector and its rules. Nothing here
 * decides: Rust checks every name, the review's gate and the connector's
 * rule; this file only carries the person's gestures.
 */

import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";

export type GitEntry = {
  path: string;
  from: string | null;
  /** Git's letter for the index (`.` unchanged). */
  index: string;
  /** Git's letter for the working tree (`?` untracked). */
  worktree: string;
  untracked: boolean;
  conflicted: boolean;
};

export type GitStatus = {
  branch: string | null;
  detached: boolean;
  head: string | null;
  upstream: string | null;
  ahead: number;
  behind: number;
  entries: GitEntry[];
  truncated: boolean;
  branches: { name: string; current: boolean }[];
  stashes: { index: number; message: string }[];
};

export type PanelStatus = {
  status: GitStatus | null;
  notice: "code_git_no_repository" | "code_git_unsafe_repository" | null;
  prefix: string;
  /** Whether a commit may go now, read with the status. */
  readiness: Readiness | null;
};

export type Blocker = {
  code:
    | "review_inactive"
    | "repositories_unchecked"
    | "repository_appeared"
    | "runs_unreviewed"
    | "review_cut"
    | "changes_unreviewed"
    | "repository_unread"
    | "left_out"
    | "nested_repositories"
    | "attributes_changed"
    | "global_config_unread"
    | "run_active";
  paths: string[];
};

export type Readiness = {
  blockers: Blocker[];
  /** What also holds back a commit with the person's hooks. */
  hooksBlockers: Blocker[];
  hooksAllowed: boolean;
  signs: boolean;
};

export function isStaged(entry: GitEntry): boolean {
  return !entry.untracked && entry.index !== ".";
}

export function isUnstaged(entry: GitEntry): boolean {
  return entry.untracked || entry.worktree !== ".";
}

export function gitStatus(sessionId: string): Promise<PanelStatus> {
  return invoke<PanelStatus>("code_git_status", { request: { sessionId } });
}

export function gitStage(sessionId: string, paths: string[], staged: boolean): Promise<void> {
  return invoke<void>("code_git_stage", { request: { sessionId, paths, staged } });
}

export function gitProposeMessage(sessionId: string): Promise<string> {
  return invoke<string>("code_git_propose_message", { request: { sessionId } });
}

export function gitCommit(
  sessionId: string,
  message: string,
  runHooks: boolean,
): Promise<{ commit: string }> {
  return invoke<{ commit: string }>("code_git_commit", {
    request: { sessionId, message, runHooks },
  });
}

/** Makes a branch and switches to it (`create`), or switches to one. */
export function gitBranch(sessionId: string, name: string, create: boolean) {
  return invoke<void>("code_git_branch", { request: { sessionId, name, create } });
}

export type StashAction = "push" | "pop" | "apply" | "drop";

/** Sets the changes aside (`push`), or acts on `stash@{index}`. */
export function gitStash(
  sessionId: string,
  action: StashAction,
  options: { index?: number; message?: string; untracked?: boolean } = {},
) {
  return invoke<void>("code_git_stash", {
    request: {
      sessionId,
      action,
      index: options.index ?? null,
      message: options.message ?? "",
      untracked: options.untracked ?? false,
    },
  });
}

/** Why the commit waits, in the person's language. */
export function blockerText(blocker: Blocker): string {
  switch (blocker.code) {
    case "review_inactive":
      return t("Turn Code mode on for this chat to commit from the panel.");
    case "repositories_unchecked":
      return t(
        "Sub Rosa could not check this folder for git repositories that appeared during the run. Nothing is committed until it can.",
      );
    case "repository_appeared":
      return t(
        "A git repository appeared in this project during the run. Review it in Changes before you commit.",
      );
    case "runs_unreviewed":
      return t(
        "The run changed files that run on your side (a git hook, .envrc). Keep or revert them in Changes before you commit.",
      );
    case "review_cut":
      return t(
        "The review lists too many changes to check them all. Review them in Changes before you commit.",
      );
    case "repository_unread":
      return t(
        "Sub Rosa does not read this repository, so the review is not complete. Your hooks do not run here.",
      );
    case "left_out":
      return t(
        "The review could not record some files of the run. Your hooks run only once the review saw everything.",
      );
    case "nested_repositories":
      return t(
        "This project holds other git repositories, whose content the review does not compare. Your hooks do not run here.",
      );
    case "attributes_changed":
      return t(
        "The repository's attributes files differ from the start of the run. Your hooks run only once the review is complete.",
      );
    case "global_config_unread":
      return t(
        "Your global git configuration could not be read in full, so the review may not list everything. Your hooks do not run until it can.",
      );
    case "run_active":
      return t(
        "The assistant is still working in this project. Stop it, or wait until it is done, before you commit with your hooks.",
      );
    case "changes_unreviewed":
      return t(
        "Your hooks run the project's code, which the run may have changed. Keep or revert every change of the run in Changes before you commit with your hooks.",
      );
  }
}
