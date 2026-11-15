import "../../../styles/code-tool-rows.css";
import { useState } from "react";
import type { Diagnostic } from "../../../lib/code/events";
import { searchCount, searchHits, type ToolRow } from "../../../lib/code/tool-rows";
import { diffLineKind } from "../../../lib/code-mode";
import { t } from "../../../lib/i18n";
import { FileGlimpse } from "./FileGlimpse";
import { ReadOnlyTerminal } from "./ReadOnlyTerminal";

/*
 * A Code mode run's tool rows (lot C2.1): one per call, drawn from the code
 * events of that call (`src/lib/code/tool-rows.ts`). The row's line says what
 * the call touched (the file and its lines, the command and its exit code,
 * the query and its count, the modification's strategy, formatter and
 * diagnostics); opening the row shows it (the compact diff, the output in a
 * terminal that only reads, the file's lines, the hits).
 *
 * No motion: a run makes dozens of these rows, seen all day.
 */

/** The kinds a row is drawn for; other calls keep the chat's plain row. */
export function hasCodeToolRow(row: ToolRow | null): row is ToolRow {
  return (
    row !== null &&
    (row.kind === "edit" || row.kind === "shell" || row.kind === "read" || row.kind === "search")
  );
}

/** A modification found its text by a tolerant strategy, not exactly. */
export function isApproximateEdit(row: ToolRow): boolean {
  const strategy = row.detail?.edit?.strategy;
  return Boolean(strategy) && strategy !== "exact";
}

function countLabel(count: number, one: string, many: string): string {
  return count === 1 ? one : many;
}

function diagnosticsLabel(diagnostics: Diagnostic[]): string | null {
  const errors = diagnostics.filter((item) => item.severity === "error").length;
  const warnings = diagnostics.filter((item) => item.severity === "warning").length;
  if (errors > 0) {
    return countLabel(errors, t("1 error"), t("{count} errors", { count: errors }));
  }
  if (warnings > 0) {
    return countLabel(warnings, t("1 warning"), t("{count} warnings", { count: warnings }));
  }
  if (diagnostics.length > 0) {
    return countLabel(
      diagnostics.length,
      t("1 note"),
      t("{count} notes", { count: diagnostics.length }),
    );
  }
  return null;
}

/** The facts on the row's line, after its label. */
export function CodeToolMeta({ row }: { row: ToolRow }) {
  const detail = row.detail;
  if (row.kind === "edit") {
    const edit = detail?.edit;
    const diagnostics = diagnosticsLabel(edit?.diagnostics ?? []);
    return (
      <span className="code-tool-meta">
        {detail?.path ? <span className="code-tool-path">{detail.path}</span> : null}
        {edit && (edit.added > 0 || edit.removed > 0) ? (
          <span className="code-tool-counts">
            <span data-kind="add">+{edit.added}</span>{" "}
            <span data-kind="remove">-{edit.removed}</span>
          </span>
        ) : null}
        {isApproximateEdit(row) ? (
          <span
            className="code-tool-chip"
            data-tone="warning"
            title={t("The text to replace was found by the {strategy} strategy, not exactly.", {
              strategy: edit?.strategy ?? "",
            })}
          >
            {t("Approximate edit")}
          </span>
        ) : edit?.strategy === "exact" ? (
          <span className="code-tool-chip">{t("Exact")}</span>
        ) : null}
        {edit?.formatter_error ? (
          <span className="code-tool-chip" data-tone="warning">
            {t("Formatter failed")}
          </span>
        ) : edit?.formatter ? (
          <span className="code-tool-chip">
            {t("Formatted by {formatter}", { formatter: edit.formatter })}
          </span>
        ) : null}
        {diagnostics ? (
          <span
            className="code-tool-chip"
            data-tone={
              edit?.diagnostics?.some((item) => item.severity === "error") ? "danger" : "warning"
            }
          >
            {diagnostics}
          </span>
        ) : null}
      </span>
    );
  }
  if (row.kind === "shell") {
    return (
      <span className="code-tool-meta">
        {detail?.command ? <code className="code-tool-command">{detail.command}</code> : null}
        {row.exitCode !== undefined ? (
          <span className="code-tool-chip" data-tone={row.exitCode === 0 ? undefined : "danger"}>
            {t("Exit code {code}", { code: row.exitCode })}
          </span>
        ) : null}
      </span>
    );
  }
  if (row.kind === "read") {
    return (
      <span className="code-tool-meta">
        {detail?.path ? <span className="code-tool-path">{detail.path}</span> : null}
        {detail?.lines ? (
          <span className="code-tool-chip">
            {t("Lines {start} to {end}", { start: detail.lines.start, end: detail.lines.end })}
          </span>
        ) : null}
      </span>
    );
  }
  if (row.kind === "search") {
    const count = row.status === "running" ? undefined : searchCount(row.result);
    return (
      <span className="code-tool-meta">
        {detail?.query ? <code className="code-tool-command">{detail.query}</code> : null}
        {count !== undefined ? (
          <span className="code-tool-chip">
            {countLabel(count, t("1 result"), t("{count} results", { count }))}
          </span>
        ) : null}
      </span>
    );
  }
  return null;
}

/** The most diff lines a row shows before it says how many more. */
const DIFF_LINES = 60;

function CompactDiff({ diff }: { diff: string }) {
  const lines = diff
    .replace(/\n$/, "")
    .split("\n")
    .filter((line) => !line.startsWith("--- ") && !line.startsWith("+++ "));
  const shown = lines.slice(0, DIFF_LINES);
  return (
    <pre className="code-tool-diff">
      {shown.map((line, index) => (
        // A diff never reorders: a line's position is its identity.
        // biome-ignore lint/suspicious/noArrayIndexKey: static text
        <span key={index} data-kind={diffLineKind(line)}>
          {line || " "}
        </span>
      ))}
      {lines.length > DIFF_LINES ? (
        <span data-kind="hunk">
          {t("{count} more lines in the review", { count: lines.length - DIFF_LINES })}
        </span>
      ) : null}
    </pre>
  );
}

function Diagnostics({ items }: { items: Diagnostic[] }) {
  return (
    <ul className="code-tool-diagnostics">
      {items.map((item, index) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: one report, never reordered
        <li key={index} data-severity={item.severity}>
          {item.line !== undefined ? (
            <span className="code-tool-diagnostic-line">
              {t("Line {line}", { line: item.line })}
            </span>
          ) : null}
          <span>{item.message}</span>
          {item.source ? <span className="code-tool-diagnostic-source">{item.source}</span> : null}
        </li>
      ))}
    </ul>
  );
}

type Glimpse = { path: string; start?: number; end?: number };

/** What opening the row shows. */
export function CodeToolBody({ row }: { row: ToolRow }) {
  const [glimpse, setGlimpse] = useState<Glimpse | null>(null);
  const error = row.error ? (
    <p className="code-tool-note" data-tone="danger">
      {row.error}
    </p>
  ) : null;

  if (row.kind === "edit") {
    const edit = row.detail?.edit;
    return (
      <div className="code-tool-body">
        {error}
        {edit?.files && edit.files.length > 1 ? (
          <p className="code-tool-note">
            {t("Changed {count} files: {files}", {
              count: edit.files.length,
              files: edit.files.join(", "),
            })}
          </p>
        ) : null}
        {edit?.diff ? <CompactDiff diff={edit.diff} /> : null}
        {edit?.formatter_error ? (
          <p className="code-tool-note" data-tone="warning">
            {t("The formatter did not run cleanly, so the file is as the edit wrote it: {reason}", {
              reason: edit.formatter_error,
            })}
          </p>
        ) : null}
        {edit?.diagnostics?.length ? <Diagnostics items={edit.diagnostics} /> : null}
      </div>
    );
  }

  if (row.kind === "shell") {
    return (
      <div className="code-tool-body">
        {error}
        {row.truncated ? (
          <p className="code-tool-note">
            {t("The start of the output was cut. Its end is shown.")}
          </p>
        ) : null}
        <ReadOnlyTerminal
          text={row.output}
          label={t("Output of {command}", { command: row.detail?.command ?? row.name })}
        />
      </div>
    );
  }

  const open = (next: Glimpse) =>
    setGlimpse((current) =>
      current && current.path === next.path && current.start === next.start ? null : next,
    );

  if (row.kind === "read") {
    const path = row.detail?.path;
    const lines = row.detail?.lines;
    return (
      <div className="code-tool-body">
        {error}
        {path ? (
          <button
            type="button"
            className="code-tool-link"
            aria-expanded={glimpse !== null}
            onClick={() => open({ path, start: lines?.start, end: lines?.end })}
          >
            {lines
              ? t("Show lines {start} to {end} of {path}", {
                  start: lines.start,
                  end: lines.end,
                  path,
                })
              : t("Show {path}", { path })}
          </button>
        ) : null}
        {glimpse ? <FileGlimpse {...glimpse} onClose={() => setGlimpse(null)} /> : null}
      </div>
    );
  }

  if (row.kind === "search") {
    const hits = searchHits(row.result);
    return (
      <div className="code-tool-body">
        {error}
        {hits.length === 0 && row.status !== "running" ? (
          <p className="code-tool-note">{t("No result to open.")}</p>
        ) : null}
        <ul className="code-tool-hits">
          {hits.map((hit) => (
            <li key={`${hit.path}:${hit.line ?? ""}:${hit.text ?? ""}`}>
              <button
                type="button"
                className="code-tool-link"
                onClick={() => open({ path: hit.path, start: hit.line })}
              >
                <span className="code-tool-path">
                  {hit.line !== undefined ? `${hit.path}:${hit.line}` : hit.path}
                </span>
                {hit.text ? <span className="code-tool-hit-text">{hit.text}</span> : null}
              </button>
            </li>
          ))}
        </ul>
        {glimpse ? <FileGlimpse {...glimpse} onClose={() => setGlimpse(null)} /> : null}
      </div>
    );
  }
  return error;
}
