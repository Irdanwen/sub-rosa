/**
 * The tool half of the Hermes adapter, on the webview side (lot C2.1).
 *
 * ADR-0123 says a second Hermes adapter, should the webview ever need one,
 * must produce the Rust adapter's output from the same frames. The chat's
 * tool rows need it: the rows of a Code mode run are drawn from code events
 * (what a call read, changed, ran or found), not from the chat's one-line
 * label. This module ports the tool frames of `src-tauri/src/code/hermes_adapter.rs`
 * (`tool.start`, `tool.progress`, `tool.complete`, `agent.terminal.output`)
 * and nothing else: the turn and message frames stay the chat's own
 * (`hermes-control-plane`). `src/test/code-tool-events.test.ts` runs the
 * recorded run's frames through it and compares with the Rust golden output.
 *
 * Every field may be missing, renamed or of another type after a runtime
 * bump, so nothing here trusts a shape, like the Rust side.
 */

import type {
  CodeEvent,
  Diagnostic,
  DiagnosticSeverity,
  EditDetail,
  LineRange,
  TodoItem,
  TodoStatus,
  ToolDetail,
  ToolKind,
} from "./events";

/** `TERMINAL_OUTPUT_MAX_CHARS` in Rust: the end of a log is kept. */
export const TERMINAL_OUTPUT_MAX_CHARS = 16 * 1024;
const DIFF_MAX_CHARS = 64 * 1024;
const SUMMARY_MAX_CHARS = 2 * 1024;

type Json = Record<string, unknown>;

function isRecord(value: unknown): value is Json {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function nonEmpty(value: unknown): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim();
  return trimmed ? trimmed : undefined;
}

function scalar(value: unknown): string | undefined {
  if (typeof value === "string") return nonEmpty(value);
  if (typeof value === "number" && Number.isFinite(value)) return String(value);
  return undefined;
}

/** The first non-empty string among `keys`; streamed text keeps its spaces. */
function textOf(value: unknown, keys: string[], trim: boolean): string | undefined {
  if (!isRecord(value)) return undefined;
  for (const key of keys) {
    const text = value[key];
    if (typeof text !== "string") continue;
    const kept = trim ? text.trim() : text;
    if (kept) return kept;
  }
  return undefined;
}

/** Keeps the beginning, at most `max` characters (code points, like Rust's chars). */
function clipStart(text: string, max: number): string {
  const chars = Array.from(text);
  return chars.length > max ? chars.slice(0, max).join("") : text;
}

/** Keeps the end, at most `max` characters: where a failure is. */
function clipEnd(text: string, max: number): { text: string; truncated: boolean } {
  const chars = Array.from(text);
  if (chars.length <= max) return { text, truncated: false };
  return { text: chars.slice(chars.length - max).join(""), truncated: true };
}

/** Removes terminal colour sequences (`ESC [ … letter`), as Rust does. */
export function stripAnsi(text: string): string {
  let out = "";
  for (let index = 0; index < text.length; index += 1) {
    const ch = text[index];
    if (ch === "\u001b") {
      if (text[index + 1] === "[") {
        index += 2;
        while (index < text.length && !/[A-Za-z]/.test(text[index] ?? "")) index += 1;
      }
      continue;
    }
    out += ch;
  }
  return out;
}

/** `tool_kind` in Rust. */
export function toolKind(name: string): ToolKind {
  switch (name) {
    case "read_file":
    case "view":
    case "read":
    case "cat":
      return "read";
    case "write_file":
    case "patch":
    case "edit":
    case "edit_file":
    case "apply_patch":
    case "str_replace":
    case "multi_edit":
      return "edit";
    case "terminal":
    case "process":
    case "execute_code":
    case "read_terminal":
    case "close_terminal":
    case "shell":
    case "bash":
      return "shell";
    case "search_files":
    case "grep":
    case "glob":
    case "find":
    case "web_search":
    case "session_search":
      return "search";
    case "delegate_task":
    case "task":
    case "subagent":
      return "delegate";
    default:
      return "other";
  }
}

function readLines(args: Json): LineRange | undefined {
  const offset = typeof args.offset === "number" && args.offset >= 1 ? args.offset : 1;
  const limit = args.limit;
  if (typeof limit !== "number" || !Number.isInteger(limit) || limit <= 0) return undefined;
  const start = Math.floor(offset);
  return { start, end: start + limit - 1 };
}

function detailFromArgs(kind: ToolKind, args: unknown): ToolDetail {
  const source = isRecord(args) ? args : {};
  const text = (key: string) => nonEmpty(source[key]);
  const detail: ToolDetail = {};
  if (kind === "read") {
    const path = text("path") ?? text("file_path");
    if (path) detail.path = path;
    const lines = readLines(source);
    if (lines) detail.lines = lines;
  } else if (kind === "edit") {
    const path = text("path") ?? text("file_path");
    if (path) detail.path = path;
  } else if (kind === "shell") {
    const command = text("command") ?? text("code") ?? text("action");
    if (command) detail.command = command;
  } else if (kind === "search") {
    const path = text("path");
    if (path) detail.path = path;
    const query = text("pattern") ?? text("query");
    if (query) detail.query = query;
  }
  return detail;
}

/** Hermes' rendered review diff back to a unified diff (`unified_from_rendered`). */
function unifiedFromRendered(rendered: string): string {
  const out: string[] = [];
  for (const line of rendered.split(/\r?\n/)) {
    const trimmed = line.trimStart();
    if (trimmed.startsWith("┊")) continue;
    const arrow = trimmed.indexOf(" → ");
    if (arrow >= 0) {
      const from = trimmed.slice(0, arrow);
      const to = trimmed.slice(arrow + 3);
      if (from.startsWith("a/") && to.startsWith("b/")) {
        out.push(`--- ${from}`, `+++ ${to}`);
        continue;
      }
    }
    out.push(line);
  }
  // `str::lines` drops one trailing empty line; `split` keeps it.
  if (out.length > 0 && out[out.length - 1] === "" && /\n$/.test(rendered)) out.pop();
  return `${out.join("\n")}\n`;
}

/** Added and removed lines of a unified diff, headers left out. */
export function countDiffLines(diff: string): { added: number; removed: number } {
  let added = 0;
  let removed = 0;
  for (const line of diff.split("\n")) {
    if (line.startsWith("+++") || line.startsWith("---")) continue;
    if (line.startsWith("+")) added += 1;
    else if (line.startsWith("-")) removed += 1;
  }
  return { added, removed };
}

const SEVERITIES: Record<string, DiagnosticSeverity> = {
  ERROR: "error",
  WARNING: "warning",
  WARN: "warning",
  INFO: "info",
  HINT: "info",
  INFORMATION: "info",
};

/** Hermes' LSP report (`SEVERITY [line:col] message (source)` lines). */
export function parseLspDiagnostics(report: string): Diagnostic[] {
  const out: Diagnostic[] = [];
  for (const raw of report.split("\n")) {
    const line = raw.trim();
    const space = line.indexOf(" ");
    if (space < 0) continue;
    const severity = SEVERITIES[line.slice(0, space)];
    if (!severity) continue;
    const rest = line.slice(space + 1);
    if (!rest.startsWith("[")) continue;
    const close = rest.indexOf("] ");
    if (close < 0) continue;
    const position = rest.slice(1, close);
    let message = rest.slice(close + 2);
    const lineNumber = Number.parseInt(position.split(":")[0] ?? "", 10);
    let source: string | undefined;
    const open = message.lastIndexOf(" (");
    if (open >= 0 && message.endsWith(")")) {
      source = message.slice(open + 2).replace(/\)+$/, "");
      message = message.slice(0, open);
    }
    const diagnostic: Diagnostic = { severity, message };
    if (/^\d+$/.test(position.split(":")[0] ?? "")) diagnostic.line = lineNumber;
    if (source !== undefined) diagnostic.source = source;
    out.push(diagnostic);
  }
  return out;
}

function lintDiagnostic(lint: unknown): Diagnostic | undefined {
  if (!isRecord(lint) || lint.status !== "error") return undefined;
  const text = textOf(lint, ["output", "message"], false);
  return {
    severity: "error",
    message: text ? clipStart(text.trim(), SUMMARY_MAX_CHARS) : "The file does not parse.",
    source: "lint",
  };
}

function editDetail(payload: Json, result: unknown): EditDetail {
  const outcome = isRecord(result) ? result : {};
  const rendered = nonEmpty(payload.inline_diff);
  const diff =
    nonEmpty(outcome.diff) !== undefined
      ? (outcome.diff as string)
      : rendered
        ? unifiedFromRendered(stripAnsi(payload.inline_diff as string))
        : undefined;
  const { added, removed } = diff ? countDiffLines(diff) : { added: 0, removed: 0 };
  const files: string[] = [];
  for (const key of ["files_modified", "files_created", "files_deleted"]) {
    const list = outcome[key];
    if (!Array.isArray(list)) continue;
    for (const entry of list) {
      const file = nonEmpty(entry);
      if (file && !files.includes(file)) files.push(file);
    }
  }
  const diagnostics =
    typeof outcome.lsp_diagnostics === "string" ? parseLspDiagnostics(outcome.lsp_diagnostics) : [];
  const lint = lintDiagnostic(outcome.lint);
  if (lint) diagnostics.push(lint);
  const edit: EditDetail = { added, removed };
  const strategy = nonEmpty(outcome.strategy);
  if (strategy) edit.strategy = strategy;
  const formatter = nonEmpty(outcome.formatter);
  if (formatter) edit.formatter = formatter;
  const formatterError = nonEmpty(outcome.formatter_error);
  if (formatterError) edit.formatter_error = clipStart(formatterError, SUMMARY_MAX_CHARS);
  if (diagnostics.length) edit.diagnostics = diagnostics;
  if (diff) edit.diff = clipStart(diff, DIFF_MAX_CHARS);
  if (files.length >= 2) edit.files = files;
  return edit;
}

function toolError(payload: Json, result: unknown): string | undefined {
  const explicit = textOf(payload, ["error"], false) ?? textOf(result, ["error"], false);
  if (explicit) return clipStart(explicit, SUMMARY_MAX_CHARS);
  if (payload.status === "error" || payload.status === "failed") return "The tool call failed.";
  if (isRecord(result) && result.success === false) return "The tool call failed.";
  return undefined;
}

function shellOutput(result: unknown): string | undefined {
  if (typeof result === "string") return result || undefined;
  if (!isRecord(result)) return undefined;
  if (typeof result.output === "string") return result.output;
  const stdout = typeof result.stdout === "string" ? result.stdout : "";
  const stderr = typeof result.stderr === "string" ? result.stderr : "";
  if (!stdout && !stderr) return undefined;
  if (stdout && stderr) return `${stdout}\n${stderr}`;
  return stdout || stderr;
}

const TODO_STATUSES: readonly TodoStatus[] = ["pending", "in_progress", "completed", "cancelled"];

function todoItem(value: unknown): TodoItem | undefined {
  if (!isRecord(value)) return undefined;
  const content = textOf(value, ["content", "text", "title"], true);
  if (!content) return undefined;
  const status = TODO_STATUSES.find((known) => known === value.status) ?? "pending";
  const item: TodoItem = { content, status };
  const id = scalar(value.id);
  if (id) item.id = id;
  return item;
}

export function callIdOf(payload: Json): string {
  for (const key of ["tool_id", "tool_call_id", "toolCallId", "call_id", "id"]) {
    const id = scalar(payload[key]);
    if (id) return id;
  }
  return "tool";
}

function toolNameOf(payload: Json): string | undefined {
  for (const key of ["name", "tool_name", "tool"]) {
    const name = nonEmpty(payload[key]);
    if (name) return name;
  }
  return undefined;
}

function argsOf(payload: Json): unknown {
  return payload.args ?? payload.arguments;
}

/** The tool frames of one Hermes session, as code events. */
export class HermesToolAdapter {
  private readonly openTools = new Map<string, string>();

  adapt(frame: unknown): CodeEvent[] {
    if (!isRecord(frame)) return [];
    const payload = isRecord(frame.payload) ? frame.payload : {};
    switch (frame.type) {
      case "tool.start":
        return [this.start(payload)];
      case "tool.progress":
        return toolProgress(payload);
      case "tool.complete":
        return this.complete(payload);
      case "agent.terminal.output":
        return backgroundOutput(payload);
      default:
        return [];
    }
  }

  start(payload: Json): CodeEvent {
    const callId = callIdOf(payload);
    const name = toolNameOf(payload) ?? "tool";
    this.openTools.set(callId, name);
    const kind = toolKind(name);
    const args = argsOf(payload);
    const label = nonEmpty(payload.context);
    return {
      type: "tool.started",
      call_id: callId,
      name,
      kind,
      ...(label ? { label: clipStart(label, SUMMARY_MAX_CHARS) } : {}),
      ...(args === undefined ? {} : nonEmptyDetail(detailFromArgs(kind, args))),
    };
  }

  complete(payload: Json): CodeEvent[] {
    const callId = callIdOf(payload);
    const remembered = this.openTools.get(callId);
    this.openTools.delete(callId);
    const name = toolNameOf(payload) ?? remembered ?? "tool";
    const kind = toolKind(name);
    const result = payload.result ?? null;
    const detail = detailFromArgs(kind, argsOf(payload));
    const error = toolError(payload, result);
    if (kind === "edit") {
      detail.edit = editDetail(payload, result);
      if (!detail.path && isRecord(result)) {
        const files = Array.isArray(result.files_modified)
          ? result.files_modified
          : Array.isArray(result.files_created)
            ? result.files_created
            : [];
        const first = nonEmpty(files[0]);
        if (first) detail.path = first;
      }
    }
    const summary = nonEmpty(payload.summary);
    const seconds = payload.duration_s;
    const completed: CodeEvent = {
      type: "tool.completed",
      call_id: callId,
      name,
      kind,
      ok: error === undefined,
      ...nonEmptyDetail(detail),
      ...(summary ? { summary: clipStart(summary, SUMMARY_MAX_CHARS) } : {}),
      ...(error ? { error } : {}),
      ...(typeof seconds === "number" && Number.isFinite(seconds) && seconds >= 0
        ? { duration_ms: Math.round(seconds * 1000) }
        : {}),
    };
    const events: CodeEvent[] = [completed];
    if (kind === "shell") {
      const output = shellOutput(result);
      if (output !== undefined) {
        const clipped = clipEnd(output, TERMINAL_OUTPUT_MAX_CHARS);
        const exitCode =
          isRecord(result) && typeof result.exit_code === "number" ? result.exit_code : undefined;
        events.push({
          type: "terminal.output",
          call_id: callId,
          text: clipped.text,
          ...(exitCode === undefined ? {} : { exit_code: exitCode }),
          truncated: clipped.truncated,
        });
      }
    }
    if (Array.isArray(payload.todos)) {
      events.push({
        type: "todo.updated",
        items: payload.todos.map(todoItem).filter((item): item is TodoItem => Boolean(item)),
      });
    }
    return events;
  }
}

function nonEmptyDetail(detail: ToolDetail): { detail?: ToolDetail } {
  return Object.keys(detail).length > 0 ? { detail } : {};
}

function toolProgress(payload: Json): CodeEvent[] {
  const text = textOf(payload, ["output", "text", "preview", "message", "summary"], false);
  return text ? [{ type: "tool.progress", call_id: callIdOf(payload), text }] : [];
}

function backgroundOutput(payload: Json): CodeEvent[] {
  const chunk =
    typeof payload.chunk === "string"
      ? payload.chunk
      : typeof payload.text === "string"
        ? payload.text
        : undefined;
  if (chunk === undefined) return [];
  const clean = stripAnsi(chunk);
  if (!clean) return [];
  const clipped = clipEnd(clean, TERMINAL_OUTPUT_MAX_CHARS);
  const processId = scalar(payload.process_id) ?? scalar(payload.processId) ?? scalar(payload.id);
  return [
    {
      type: "terminal.output",
      ...(processId ? { process_id: processId } : {}),
      text: clipped.text,
      truncated: clipped.truncated,
    },
  ];
}

/** A stored tool result: JSON when it was JSON, else the text. */
export function storedToolResult(content: unknown): unknown {
  if (typeof content !== "string") return content;
  const trimmed = content.trim();
  if (!trimmed.startsWith("{") && !trimmed.startsWith("[")) return content;
  try {
    return JSON.parse(trimmed);
  } catch {
    return content;
  }
}
