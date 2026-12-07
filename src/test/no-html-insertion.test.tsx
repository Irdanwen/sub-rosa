import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RunMirror } from "../lib/code/supervision";

// A title, a project, a model or a file name that came from a mirror or from
// a model is text, never markup (C6.3, ADR-0130). The mirror's filters drop
// path marks and credentials, not angle brackets, so the screens are the
// last wall: React writes text, and nothing in the app inserts a string as
// HTML. Two rules, both enforced here:
//
// 1. The only HTML insertions in the frontend are the HUD windows' own
//    icons, rendered by `renderToStaticMarkup` from a component of the
//    icon set; a new one has to ask for this list to grow, in review.
// 2. The phone's run screens, handed a hostile title, project, model, file
//    name and approval summary, write them as text and create no element.
//
// Sources are read through Vite (import.meta.glob), never node:fs: the test
// tsconfig has no @types/node.
const sources = import.meta.glob("../**/*.{ts,tsx}", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

const SINKS = [
  "dangerouslySetInnerHTML",
  "innerHTML",
  "outerHTML",
  "insertAdjacentHTML",
  "document.write",
  "createContextualFragment",
  "DOMParser",
  "srcdoc",
  "rehypeRaw",
  "rehype-raw",
  "allowDangerousHtml",
];

/// The HUD windows set their icons by markup, from the icon set only.
const ICON_ASSIGNMENTS: Record<string, number> = {
  "../hud.ts": 3,
  "../agent-hud.ts": 1,
};

/// Reads, never insertions: the note's block handle gives a drag the HTML
/// ProseMirror serialized from the note itself (`serializeForClipboard`), as
/// ProseMirror's own drag does (main 1.97.5, ADR-0037). Exactly this line.
const HTML_READS: Record<string, string> = {
  "../components/note-editor/BlockHandle.tsx":
    'event.dataTransfer.setData("text/html", dom.innerHTML);',
};

describe("no title or name is inserted as HTML", () => {
  it("has no HTML sink outside the HUD icons", () => {
    const found: Record<string, string[]> = {};
    for (const [path, text] of Object.entries(sources)) {
      if (path.startsWith("./") || path.startsWith("../test/")) continue;
      const hits = SINKS.filter((sink) => text.includes(sink));
      if (hits.length > 0) found[path] = hits;
    }
    expect(Object.keys(found).sort()).toEqual(
      [...Object.keys(ICON_ASSIGNMENTS), ...Object.keys(HTML_READS)].sort(),
    );
    for (const [path, read] of Object.entries(HTML_READS)) {
      expect(found[path]).toEqual(["innerHTML"]);
      const text = sources[path] as string;
      const lines = text.split("\n").filter((line) => line.includes("innerHTML"));
      expect(lines.map((line) => line.trim())).toEqual([read]);
    }
    for (const [path, count] of Object.entries(ICON_ASSIGNMENTS)) {
      expect(found[path]).toEqual(["innerHTML"]);
      const text = sources[path] as string;
      const assignments = text.split("\n").filter((line) => line.includes(".innerHTML"));
      expect(assignments).toHaveLength(count);
      // Each assignment is the static markup of one component, nothing else.
      for (const line of assignments) {
        expect(line).toMatch(/\.innerHTML = renderToStaticMarkup\($/);
      }
    }
  });
});

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));

import { CodeRunScreen } from "../components/mobile/screens/code/CodeRunScreen";
import { CodeRunsScreen } from "../components/mobile/screens/code/CodeRunsScreen";

const RUN = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f70";
const HOSTILE = "<img src=x onerror=alert(1)>";
const SCRIPT = "<script>alert(2)</script>";

const mirror: RunMirror = {
  id: "0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f70",
  runId: RUN,
  deviceId: "mac",
  here: false,
  title: HOSTILE,
  project: SCRIPT,
  engine: "hermes",
  mode: "build",
  model: "kimi-k2-7-code",
  budgetUsd: 2,
  spentUsd: 0.38,
  status: "running",
  phase: "waiting",
  stepCount: 1,
  steps: [
    {
      n: 1,
      by: "tool",
      tool: "write_file",
      files: 1,
      names: ["<b>x</b>.rs"],
      cost: null,
      at: null,
    },
  ],
  createdAt: "2026-11-17T10:00:00Z",
  updatedAt: "2026-11-17T10:05:00Z",
  endedAt: null,
};

beforeEach(() => {
  vi.clearAllMocks();
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "code_run_mirrors_list") return [mirror];
    if (command === "code_approval_requests_list") {
      return [
        {
          id: "6f1d2c3b-4a59-4e6f-8a7b-9c0d1e2f3a4b",
          runId: RUN,
          deviceId: "mac",
          callId: "call_7",
          tool: "terminal",
          summary: HOSTILE,
          rule: "0123456789abcdef",
          expiresAt: "2099-01-01T00:00:00Z",
          status: "open",
          outcome: null,
          createdAt: "2026-11-17T10:05:00Z",
          updatedAt: "2026-11-17T10:05:00Z",
          answeredHere: false,
        },
      ];
    }
    if (command === "code_approval_keys_list") return [];
    if (command === "code_phone_turns_list") return [];
    return "ok";
  });
});

const NO_MARKUP = "img, script, b, [onerror], [onload]";

describe("the phone's run screens write a hostile title as text", () => {
  it("lists a run with markup in its title and project as text", async () => {
    const { container } = render(
      <CodeRunsScreen onBack={() => {}} onOpenRun={() => {}} onOpenKeys={() => {}} />,
    );
    expect(await screen.findByText(HOSTILE)).toBeInTheDocument();
    expect(container.querySelector(NO_MARKUP)).toBeNull();
  });

  it("shows a run, its files and an approval's summary as text", async () => {
    const { container } = render(
      <CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} />,
    );
    expect(await screen.findAllByText(/alert\(1\)/)).not.toHaveLength(0);
    expect(container.querySelector(NO_MARKUP)).toBeNull();
  });
});
