import { describe, expect, it } from "vitest";
import type { CodeEvent } from "../lib/code/events";
// Written by the Rust tests (src-tauri/src/code/hermes_adapter.rs), never by
// hand: the webview's tool adapter must produce the same tool events from the
// same frames (ADR-0123, point 4).
import recordedEvents from "../lib/code/fixtures/hermes-v0.19-run.events.json";
import recordedFrames from "../lib/code/fixtures/hermes-v0.19-run.frames.json";
import {
  HermesToolAdapter,
  parseLspDiagnostics,
  stripAnsi,
  toolKind,
} from "../lib/code/tool-events";
import {
  foldToolEvents,
  resolveInFolder,
  searchCount,
  searchHits,
  toolRowOf,
} from "../lib/code/tool-rows";

const TOOL_TYPES = new Set([
  "tool.started",
  "tool.progress",
  "tool.completed",
  "terminal.output",
  "todo.updated",
]);

describe("the webview's Hermes tool adapter (lot C2.1)", () => {
  it("produces the Rust adapter's tool events from the recorded run", () => {
    const adapter = new HermesToolAdapter();
    const produced = recordedFrames.frames.flatMap((frame) => adapter.adapt(frame));
    const golden = (recordedEvents.events as CodeEvent[]).filter((event) =>
      TOOL_TYPES.has(event.type),
    );
    expect(golden.length).toBeGreaterThan(2);
    expect(produced).toEqual(golden);
  });

  it("puts tools in the same families as Rust", () => {
    expect(toolKind("patch")).toBe("edit");
    expect(toolKind("terminal")).toBe("shell");
    expect(toolKind("read_file")).toBe("read");
    expect(toolKind("search_files")).toBe("search");
    expect(toolKind("delegate_task")).toBe("delegate");
    expect(toolKind("browser_click")).toBe("other");
  });

  it("reads a patch's diff, strategy, formatter and diagnostics", () => {
    const [completed] = new HermesToolAdapter().complete({
      tool_id: "patch:1",
      name: "patch",
      args: { path: "src/a.ts" },
      duration_s: 0.25,
      result: {
        success: true,
        diff: "--- a/src/a.ts\n+++ b/src/a.ts\n@@ -1,2 +1,2 @@\n-const a = 1;\n+const a = 2;\n b();\n",
        strategy: "line_trimmed",
        formatter: "biome",
        lsp_diagnostics:
          '<diagnostics file="src/a.ts">\nERROR [2:1] Cannot find name b (ts)\n</diagnostics>',
        lint: { status: "error", output: "Unexpected token" },
      },
    });
    expect(completed).toMatchObject({
      type: "tool.completed",
      ok: true,
      duration_ms: 250,
      detail: {
        path: "src/a.ts",
        edit: {
          added: 1,
          removed: 1,
          strategy: "line_trimmed",
          formatter: "biome",
          diagnostics: [
            { severity: "error", message: "Cannot find name b", line: 2, source: "ts" },
            { severity: "error", message: "Unexpected token", source: "lint" },
          ],
        },
      },
    });
  });

  it("keeps the end of a long shell output and says it was cut", () => {
    const events = new HermesToolAdapter().complete({
      tool_id: "terminal:0",
      name: "terminal",
      args: { command: "cargo test" },
      result: { output: `${"x".repeat(20_000)}END`, exit_code: 101 },
    });
    const output = events.find((event) => event.type === "terminal.output");
    expect(output).toMatchObject({ exit_code: 101, truncated: true });
    expect(output?.type === "terminal.output" && output.text.endsWith("END")).toBe(true);
  });

  it("strips colours and parses no line that is not a diagnostic", () => {
    expect(stripAnsi("\u001b[38;2;1;2;3mred\u001b[0m")).toBe("red");
    expect(parseLspDiagnostics("<diagnostics>\nnot one\n</diagnostics>")).toEqual([]);
  });
});

describe("a chat's tool rows", () => {
  it("fold a call's phases into one row", () => {
    const adapter = new HermesToolAdapter();
    const events = recordedFrames.frames.flatMap((frame) => adapter.adapt(frame));
    const rows = foldToolEvents(events);
    expect(rows.get("write_file:0")).toMatchObject({
      kind: "edit",
      status: "ok",
      label: "Writing hello.py",
    });
    expect(rows.get("terminal:0")).toMatchObject({
      kind: "shell",
      status: "ok",
      output: "bonjour",
      exitCode: 0,
      detail: { command: "python3 hello.py" },
    });
  });

  it("build the same row from a stored call as from its live frames", () => {
    const stored = toolRowOf(
      "call_1",
      { tool: "terminal", args: { command: "ls" }, result: '{"output": "a\\nb", "exit_code": 0}' },
      "complete",
    );
    const live = toolRowOf(
      "call_1",
      {
        tool: "terminal",
        complete: { args: { command: "ls" }, result: { output: "a\nb", exit_code: 0 } },
      },
      "complete",
    );
    expect(stored).toEqual(live);
    expect(stored).toMatchObject({ output: "a\nb", exitCode: 0, status: "ok" });
  });

  it("show a running call with its arguments and its progress", () => {
    const row = toolRowOf(
      "t",
      { tool: "terminal", args: { command: "npm test" }, progress: "PASS a" },
      "running",
    );
    expect(row).toMatchObject({
      status: "running",
      output: "PASS a",
      detail: { command: "npm test" },
    });
  });

  it("draw nothing from a call the chat kept no name of", () => {
    expect(toolRowOf("t", undefined, "complete")).toBeNull();
    expect(toolRowOf("t", { args: {} }, "complete")).toBeNull();
  });

  it("mark a failed call failed", () => {
    expect(toolRowOf("t", { tool: "patch", args: { path: "a" } }, "failed")?.status).toBe("failed");
  });
});

describe("a search row's hits", () => {
  it("reads grep lines and structured matches", () => {
    expect(searchHits("src/a.ts:12:  const x = 1\nsrc/b.ts:3:y")).toEqual([
      { path: "src/a.ts", line: 12, text: "const x = 1" },
      { path: "src/b.ts", line: 3, text: "y" },
    ]);
    expect(searchHits({ matches: [{ path: "a.rs", line: 4, content: " fn x() " }] })).toEqual([
      { path: "a.rs", line: 4, text: "fn x()" },
    ]);
    expect(searchCount({ total_count: 7, matches: [] })).toBe(7);
    expect(searchCount("nothing found")).toBeUndefined();
  });

  it("resolves a path inside the folder and never above it", () => {
    expect(resolveInFolder("/w/repo", "src/./a.ts")).toBe("/w/repo/src/a.ts");
    expect(resolveInFolder("/w/repo/", "a/../b")).toBe("/w/repo/b");
    expect(resolveInFolder("/w/repo", "../secret")).toBeNull();
    expect(resolveInFolder(null, "a")).toBeNull();
    expect(resolveInFolder(null, "/abs")).toBe("/abs");
  });
});
