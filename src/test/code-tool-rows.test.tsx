import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const fileText = vi.hoisted(() => vi.fn());
vi.mock("../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/tauri")>()),
  hermesBridgeFileText: fileText,
}));

import { AgentToolPartRow } from "../components/agent/AgentToolRow";
import type { AgentChatToolPart } from "../lib/agent-chat-runtime";
import { setActiveCodeFolder } from "../lib/code/tool-rows";

function part(overrides: Partial<AgentChatToolPart>): AgentChatToolPart {
  return {
    type: "tool",
    id: "call_1",
    name: "Ran a command",
    text: "",
    status: "complete",
    ...overrides,
  };
}

/** Opens every row, the way a click on its line does. */
function openRows(container: HTMLElement) {
  for (const details of container.querySelectorAll("details")) {
    act(() => {
      details.open = true;
      details.dispatchEvent(new Event("toggle"));
    });
  }
}

afterEach(() => {
  setActiveCodeFolder(null);
  fileText.mockReset();
});

describe("a Code mode tool row (lot C2.1)", () => {
  it("shows a modification's file, counts, strategy, formatter and diagnostics", () => {
    const { container } = render(
      <AgentToolPartRow
        part={part({
          name: "Edited a file",
          raw: {
            tool: "patch",
            args: { path: "src/db/migrations.rs" },
            result: {
              diff: "--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-a\n+b\n+c\n",
              strategy: "whitespace_normalized",
              formatter: "rustfmt",
              lsp_diagnostics: "ERROR [4:2] unused import (clippy)",
            },
          },
        })}
      />,
    );
    expect(screen.getByText("src/db/migrations.rs")).toBeTruthy();
    expect(screen.getByText("+2")).toBeTruthy();
    expect(screen.getByText("-1")).toBeTruthy();
    expect(screen.getByText("Approximate edit")).toBeTruthy();
    expect(screen.getByText("Formatted by rustfmt")).toBeTruthy();
    expect(screen.getByText("1 error")).toBeTruthy();
    expect(screen.queryByText("unused import")).toBeNull();
    openRows(container);
    expect(screen.getByText("unused import")).toBeTruthy();
  });

  it("says an exact modification is exact and draws no warning", () => {
    render(
      <AgentToolPartRow
        part={part({
          raw: { tool: "patch", args: { path: "a.ts" }, result: { strategy: "exact" } },
        })}
      />,
    );
    expect(screen.getByText("Exact")).toBeTruthy();
    expect(screen.queryByText("Approximate edit")).toBeNull();
  });

  it("shows a command, its exit code and its output in a terminal that only reads", () => {
    const { container } = render(
      <AgentToolPartRow
        part={part({
          raw: {
            tool: "terminal",
            args: { command: "cargo test" },
            result: { output: "test result: FAILED", exit_code: 101 },
          },
        })}
      />,
    );
    expect(screen.getByText("cargo test")).toBeTruthy();
    expect(screen.getByText("Exit code 101").getAttribute("data-tone")).toBe("danger");
    expect(container.querySelector(".code-terminal")).toBeNull();
    openRows(container);
    expect(container.querySelector(".code-terminal-text")?.textContent).toBe("test result: FAILED");
    expect(container.querySelector("textarea, input")).toBeNull();
  });

  it("opens the lines a read read, inside the run's folder", async () => {
    setActiveCodeFolder("/work/repo");
    fileText.mockResolvedValue("one\ntwo\nthree\nfour\n");
    const { container } = render(
      <AgentToolPartRow
        part={part({
          raw: {
            tool: "read_file",
            args: { path: "src/a.rs", offset: 2, limit: 2 },
            result: "two\nthree",
          },
        })}
      />,
    );
    expect(screen.getByText("Lines 2 to 3")).toBeTruthy();
    openRows(container);
    fireEvent.click(screen.getByRole("button", { name: "Show lines 2 to 3 of src/a.rs" }));
    expect(await screen.findByText("three")).toBeTruthy();
    expect(fileText).toHaveBeenCalledWith("/work/repo/src/a.rs");
    expect(screen.queryByText("four")).toBeNull();
  });

  it("lists a search's hits, each one opening its file at its line", async () => {
    setActiveCodeFolder("/work/repo");
    fileText.mockResolvedValue("a\nb\nCREATE VIRTUAL TABLE notes_fts\n");
    const { container } = render(
      <AgentToolPartRow
        part={part({
          raw: {
            tool: "search_files",
            args: { pattern: "CREATE VIRTUAL TABLE" },
            result:
              "src/db/fts.rs:3:CREATE VIRTUAL TABLE notes_fts\nsrc/db/b.rs:9:CREATE VIRTUAL TABLE x",
          },
        })}
      />,
    );
    expect(screen.getByText("2 results")).toBeTruthy();
    openRows(container);
    fireEvent.click(screen.getByRole("button", { name: /src\/db\/fts\.rs:3/ }));
    expect(await screen.findByText("As the file is now")).toBeTruthy();
    expect(fileText).toHaveBeenCalledWith("/work/repo/src/db/fts.rs");
  });

  it("keeps the plain row for a call it cannot read", () => {
    const { container } = render(<AgentToolPartRow part={part({ text: "done" })} />);
    expect(container.querySelector("[data-code-kind]")).toBeNull();
    expect(screen.getByText("done")).toBeTruthy();
  });
});
