/**
 * Trust labels (lot C8.1, idea 10, ADR-0141), the webview's side: where a
 * tool's result came from, by the tool that produced it, never by what it
 * says. The table is shared with Rust (`code::auto::labels`), so a passage
 * the window frames as coming from the web is exactly what the auto mode's
 * judge is told came from the web.
 */

import sources from "./trust-sources.json";

export type TrustLabel = "user" | "repo" | "web" | "agent" | "other";

const LABELS: readonly TrustLabel[] = ["user", "repo", "web", "agent", "other"];

function parse(value: unknown): TrustLabel | null {
  return typeof value === "string" && (LABELS as readonly string[]).includes(value)
    ? (value as TrustLabel)
    : null;
}

const exact = new Map<string, TrustLabel>();
for (const [tool, label] of Object.entries(sources.exact as Record<string, unknown>)) {
  const parsed = parse(label);
  if (parsed) exact.set(tool, parsed);
}
const prefixes: [string, TrustLabel][] = [];
for (const entry of sources.prefixes as unknown[]) {
  if (Array.isArray(entry) && typeof entry[0] === "string") {
    const parsed = parse(entry[1]);
    if (parsed) prefixes.push([entry[0], parsed]);
  }
}
const fallback: TrustLabel = parse(sources.default) ?? "other";

/** The label of a tool's result, by the tool's name alone. */
export function trustLabelOf(tool: string): TrustLabel {
  const found = exact.get(tool);
  if (found) return found;
  return prefixes.find(([prefix]) => tool.startsWith(prefix))?.[1] ?? fallback;
}

/** Whether a row's result is framed in the window: a passage from the web
 * or from another agent. */
export function isFramed(label: TrustLabel): label is "web" | "agent" {
  return label === "web" || label === "agent";
}
