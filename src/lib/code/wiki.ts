/**
 * The private code wiki (lot C8.3, ADR-0144): the working folder read into
 * pages that cite their lines, and a question answered from it with its
 * sources. Rust reads, indexes and answers (`src-tauri/src/code/wiki/`);
 * this module asks. An answer is the repository's text, labelled `repo`:
 * the dock shows it as such.
 */

import { invoke } from "@tauri-apps/api/core";

export type WikiState = {
  read: boolean;
  pages: number;
  files: number;
  /** Files changed since their page was written (at most 20 named). */
  stale: string[];
  /** The files changed or gone, and the folders' and architecture's pages to review or withheld. */
  stale_count: number;
  /** Pages of folders and of the architecture written from a file changed since: marked to review. */
  review_pages: number;
  /** Pages written from a file the wiki no longer reads: never given until read again. */
  withheld_pages: number;
  /** The citations were checked (an answer); a status read without the key checks none. */
  claims_checked: boolean;
  /** Sentences left out because their file changed since it was read. */
  review_claims: number;
  /** Sentences left out because their file is no longer read. */
  gone_claims: number;
  truncated: boolean;
  /** Files left out unread because they have more than one name (at most 20 named). */
  several_names: string[];
  several_names_count: number;
  /** The project's rules no longer count: it changed since the person trusted it. */
  project_rules_lapsed: boolean;
  /** Files left out for their bytes: too large, not UTF-8, or holding a NUL (at most 20 named). */
  not_text: string[];
  not_text_count: number;
  /** The files the wiki would read, when more than `max_files`: reading and asking are refused (0 otherwise). */
  too_many_files: number;
  max_files: number;
  /** Parts of the kept wiki missing or damaged, and the pages they held: not used until read again. */
  damaged_parts: number;
  damaged_pages: number;
  /** The wiki is kept in an older form: reading it again rebuilds it, and is paid. */
  older_shape: boolean;
  /** Told without the key, from counts that name no file: what changed since is not known. */
  standing_unknown: boolean;
  /** The kept wiki does not open with this key: left as it is, readings refused until it is forgotten. */
  unopened: boolean;
  /** Wikis of this folder kept under another key on this device: never opened, never touched. */
  other_wikis: number;
  /** What they take on disk (ninth pass, B40): told before the person confirms forgetting them. */
  other_bytes: number;
};

export type WikiStatus = {
  wiki: WikiState;
  to_read: number;
  to_read_chars: number;
  estimate_usd: number;
  spent_usd: number;
  model: string;
};

export type WikiReading = {
  mapped: string[];
  reduced: string[];
  failed: string[];
  cost_usd: number;
  several_names: string[];
  several_names_count: number;
  project_rules_lapsed: boolean;
  not_text: string[];
  not_text_count: number;
};

export type WikiCheck = { state: "holds" } | { state: "review" } | { state: "gone" };

export type WikiSource = {
  path: string;
  line: number;
  /** The answer cited a line it was shown. */
  shown: boolean;
  check: WikiCheck;
};

export type WikiAnswer = {
  question: string;
  answer: string;
  sources: WikiSource[];
  wiki: WikiState;
  trust: "repo";
  note: string;
  model: string;
  cost_usd: number;
  /** What the question added to the wiki was kept (the note says when not). */
  kept: boolean;
};

/** The window names its chat, never a folder: Rust reads the folder its
 * code run was granted, validated again. */
export function codeWikiStatus(sessionId: string): Promise<WikiStatus> {
  return invoke<WikiStatus>("code_wiki", { request: { action: "status", sessionId } });
}

export function codeWikiRead(sessionId: string): Promise<WikiReading> {
  return invoke<WikiReading>("code_wiki", { request: { action: "read", sessionId } });
}

export function codeWikiAsk(sessionId: string, question: string): Promise<WikiAnswer> {
  return invoke<WikiAnswer>("code_wiki", { request: { action: "ask", sessionId, question } });
}

export function codeWikiForget(sessionId: string): Promise<boolean> {
  return invoke<boolean>("code_wiki", { request: { action: "forget", sessionId } });
}

/** What forgetting the other keys' wikis of the folder did (eighth and ninth passes, B32, B36). */
export type WikiOthers = { forgotten: number; busy: number; linked: number; failed: number };

/**
 * The person's gesture alone, and only after their yes (ninth pass, B40):
 * the wikis of this folder that other keys' folders keep. Rust refuses the
 * request without `confirmed`, so a caller that forgot to ask cannot erase.
 * Call it from the confirmation's button, nowhere else.
 */
export function codeWikiForgetOthers(sessionId: string): Promise<WikiOthers> {
  return invoke<WikiOthers>("code_wiki", {
    request: { action: "forget_others", sessionId, confirmed: true },
  });
}

/** A source is shown as trustworthy only when the answer was shown its
 * line and the line still says what it said. */
export function sourceHolds(source: WikiSource): boolean {
  return source.shown && source.check.state === "holds";
}
