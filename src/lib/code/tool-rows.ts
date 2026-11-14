/**
 * A chat's tool rows as code events (lot C2.1): each call of a Code mode run
 * folded into one row model, which `src/components/code/tool-rows/` draws.
 *
 * A row is built from what the chat keeps of a call (its tool name, its
 * arguments and its result, live or stored) through the webview's Hermes
 * tool adapter (`tool-events.ts`), so the same call reads the same whether
 * it is streaming or read back from history.
 */

import { useSyncExternalStore } from "react";
import type { CodeEvent, ToolDetail, ToolKind } from "./events";
import { HermesToolAdapter, storedToolResult } from "./tool-events";

export type ToolRowStatus = "running" | "ok" | "failed";

export type ToolRow = {
  callId: string;
  /** The engine's tool name (`patch`, `terminal`), not the chat's label. */
  name: string;
  kind: ToolKind;
  label?: string;
  status: ToolRowStatus;
  detail?: ToolDetail;
  summary?: string;
  error?: string;
  durationMs?: number;
  /** What the shell printed, or its latest progress line while it runs. */
  output: string;
  exitCode?: number;
  /** The output was cut at its start (its end is kept). */
  truncated: boolean;
  /** The engine kept the whole output in a file. */
  savedOutput?: { path: string; chars?: number };
  /** A search's raw result, for its hits (`searchHits`). */
  result?: unknown;
};

function blankRow(callId: string, name: string, kind: ToolKind): ToolRow {
  return { callId, name, kind, status: "running", output: "", truncated: false };
}

/** Folds one event into the rows, by call. Events of no call are ignored. */
export function applyToolEvent(rows: Map<string, ToolRow>, event: CodeEvent): void {
  switch (event.type) {
    case "tool.started": {
      // A call id the runtime reuses in a later turn starts a fresh row.
      const row = blankRow(event.call_id, event.name, event.kind);
      if (event.label) row.label = event.label;
      if (event.detail) row.detail = event.detail;
      rows.set(event.call_id, row);
      return;
    }
    case "tool.progress": {
      const row = rows.get(event.call_id);
      if (row && row.status === "running") row.output = event.text;
      return;
    }
    case "tool.completed": {
      const row = rows.get(event.call_id) ?? blankRow(event.call_id, event.name, event.kind);
      row.name = event.name;
      row.kind = event.kind;
      row.status = event.ok ? "ok" : "failed";
      if (event.detail) row.detail = { ...row.detail, ...event.detail };
      if (event.summary) row.summary = event.summary;
      if (event.error) row.error = event.error;
      if (event.duration_ms !== undefined) row.durationMs = event.duration_ms;
      // A completed shell's output arrives with `terminal.output`; a progress
      // line is not its output.
      if (row.kind === "shell") row.output = "";
      rows.set(event.call_id, row);
      return;
    }
    case "terminal.output": {
      if (!event.call_id) return;
      const row = rows.get(event.call_id);
      if (!row) return;
      row.output = event.text;
      row.truncated = event.truncated;
      if (event.exit_code !== undefined) row.exitCode = event.exit_code;
      return;
    }
    case "tool.output_saved": {
      const row = rows.get(event.call_id);
      if (row) {
        row.savedOutput = { path: event.path, ...(event.chars ? { chars: event.chars } : {}) };
      }
      return;
    }
    default:
      return;
  }
}

export function foldToolEvents(events: CodeEvent[]): Map<string, ToolRow> {
  const rows = new Map<string, ToolRow>();
  for (const event of events) applyToolEvent(rows, event);
  return rows;
}

/** What the chat keeps of one call (`AgentChatToolPart.raw`). */
export type ToolCallSource = {
  /** The engine's tool name. */
  tool?: string;
  args?: unknown;
  /** The stored result (text, JSON when it was JSON). */
  result?: unknown;
  /** The latest live frames' payloads, as they came. */
  start?: Record<string, unknown>;
  complete?: Record<string, unknown>;
  progress?: string;
};

/** The row of one call, from what the chat keeps of it; `null` when the
 * chat kept nothing a row can be drawn from (an old transcript, a label). */
export function toolRowOf(
  callId: string,
  source: ToolCallSource | undefined,
  status: "running" | "complete" | "failed",
): ToolRow | null {
  if (!source) return null;
  const name =
    source.tool ??
    (typeof source.complete?.name === "string" ? source.complete.name : undefined) ??
    (typeof source.start?.name === "string" ? source.start.name : undefined);
  if (!name) return null;
  const adapter = new HermesToolAdapter();
  const rows = new Map<string, ToolRow>();
  for (const event of [adapter.start({ ...source.start, tool_id: callId, name })]) {
    applyToolEvent(rows, event);
  }
  if (source.progress)
    applyToolEvent(rows, { type: "tool.progress", call_id: callId, text: source.progress });
  if (status !== "running") {
    const payload: Record<string, unknown> = {
      ...source.complete,
      tool_id: callId,
      name,
    };
    if (payload.args === undefined && source.args !== undefined) {
      payload.args = storedToolResult(source.args);
    }
    if (payload.result === undefined && source.result !== undefined) {
      payload.result = storedToolResult(source.result);
    }
    if (status === "failed" && payload.status === undefined) payload.status = "failed";
    for (const event of adapter.complete(payload)) applyToolEvent(rows, event);
    const row = rows.get(callId);
    if (row?.kind === "search" && payload.result !== undefined) row.result = payload.result;
  } else if (source.args !== undefined) {
    const row = rows.get(callId);
    const started = adapter.start({ tool_id: callId, name, args: storedToolResult(source.args) });
    if (row && started.type === "tool.started" && started.detail) row.detail = started.detail;
  }
  return rows.get(callId) ?? null;
}

/* ------------------------------------------------------------------ *
 * The folder of the Code mode run on screen
 *
 * A row names a file as the engine gave it, relative to the run's folder.
 * Code mode's controls say which folder that is while they are shown, so a
 * row can open the file it names.
 * ------------------------------------------------------------------ */

let activeFolder: string | null = null;
const folderListeners = new Set<() => void>();

export function setActiveCodeFolder(folder: string | null): void {
  if (activeFolder === folder) return;
  activeFolder = folder;
  for (const listener of folderListeners) listener();
}

export function useActiveCodeFolder(): string | null {
  return useSyncExternalStore(
    (listener) => {
      folderListeners.add(listener);
      return () => folderListeners.delete(listener);
    },
    () => activeFolder,
  );
}

/** `path` inside `folder` when it is relative; `null` when it climbs out. */
export function resolveInFolder(folder: string | null, path: string): string | null {
  if (path.startsWith("/")) return path;
  if (!folder) return null;
  const parts: string[] = [];
  for (const part of path.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (parts.length === 0) return null;
      parts.pop();
      continue;
    }
    parts.push(part);
  }
  return `${folder.replace(/\/+$/, "")}/${parts.join("/")}`;
}

/** One hit of a search's result: a file and, when given, its line. */
export type SearchHit = { path: string; line?: number; text?: string };

/** The hits of a search's result, as far as it can be read: `path:line:text`
 * lines (grep, ripgrep), or Hermes' `{matches: [{path, line, content}]}`. */
export function searchHits(result: unknown, limit = 50): SearchHit[] {
  const value = storedToolResult(result);
  const hits: SearchHit[] = [];
  const push = (hit: SearchHit) => {
    if (hits.length < limit && hit.path) hits.push(hit);
  };
  if (value && typeof value === "object" && !Array.isArray(value)) {
    const record = value as Record<string, unknown>;
    const list = record.matches ?? record.files ?? record.results;
    if (Array.isArray(list)) {
      for (const entry of list) {
        if (typeof entry === "string") push({ path: entry });
        else if (entry && typeof entry === "object") {
          const item = entry as Record<string, unknown>;
          const path = item.path ?? item.file;
          if (typeof path !== "string") continue;
          const line = item.line ?? item.line_number;
          const text = item.content ?? item.text;
          push({
            path,
            ...(typeof line === "number" ? { line } : {}),
            ...(typeof text === "string" ? { text: text.trim() } : {}),
          });
        }
      }
      return hits;
    }
    if (typeof record.output === "string") return searchHits(record.output, limit);
  }
  if (typeof value !== "string") return hits;
  for (const raw of value.split("\n")) {
    const line = raw.trim();
    if (!line) continue;
    const match = /^([^:\s][^:]*):(\d+):(.*)$/.exec(line);
    if (match)
      push({ path: match[1] ?? "", line: Number(match[2]), text: (match[3] ?? "").trim() });
    else if (!line.includes(" ") && /[./]/.test(line)) push({ path: line });
  }
  return hits;
}

/** How many results a search's result holds, when it says. */
export function searchCount(result: unknown): number | undefined {
  const value = storedToolResult(result);
  if (value && typeof value === "object" && !Array.isArray(value)) {
    const record = value as Record<string, unknown>;
    for (const key of ["total_count", "count", "total"]) {
      if (typeof record[key] === "number") return record[key] as number;
    }
  }
  const hits = searchHits(value, Number.POSITIVE_INFINITY);
  return hits.length > 0 ? hits.length : undefined;
}
