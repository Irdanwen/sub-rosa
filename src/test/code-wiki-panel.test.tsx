// The code wiki in the dock (lot C8.3, ADR-0144): the state of the
// folder's wiki, a reading the person starts after seeing its estimate, an
// answer shown as the repository's text, and its sources opening the file
// at their line, a source the answer was not shown struck through.

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), openDock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("../lib/code/dock", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/code/dock")>()),
  openDock: mocks.openDock,
}));

import { WikiPanel } from "../components/code/wiki/WikiPanel";

const STATE = {
  read: false,
  pages: 0,
  files: 12,
  stale: [],
  stale_count: 0,
  claims_checked: false,
  moved_claims: 0,
  ambiguous_claims: 0,
  review_claims: 0,
  gone_claims: 0,
  truncated: false,
  several_names: [] as string[],
  several_names_count: 0,
};

const STATUS = {
  wiki: STATE,
  to_read: 12,
  to_read_chars: 40_000,
  estimate_usd: 0.012,
  spent_usd: 0,
  model: "e2ee-glm-5-3-flash",
};

const ANSWER = {
  question: "Where is login?",
  answer: "In src/app.py [src/app.py:3].",
  sources: [
    { path: "src/app.py", line: 3, shown: true, check: { state: "holds" } },
    { path: "made/up.rs", line: 9, shown: false, check: { state: "gone" } },
  ],
  wiki: { ...STATE, read: true, pages: 4, stale: ["src/app.py"], stale_count: 1 },
  trust: "repo",
  note: "This answer was written by a model...",
  model: "e2ee-glm-5-3-flash",
  cost_usd: 0.001,
};

beforeEach(() => {
  mocks.invoke.mockReset();
  mocks.openDock.mockReset();
  mocks.invoke.mockImplementation(
    async (_command: string, args: { request: { action: string } }) => {
      if (args.request.action === "status") return STATUS;
      if (args.request.action === "ask") return ANSWER;
      if (args.request.action === "read")
        return { mapped: [], reduced: [], failed: [], cost_usd: 0 };
      return true;
    },
  );
});

describe("the code wiki panel", () => {
  it("says what a reading would cost before the person starts it", async () => {
    render(<WikiPanel sessionId="s1" />);
    expect(await screen.findByText("This folder has not been read into a wiki yet.")).toBeTruthy();
    fireEvent.click(screen.getByText("Read 12 files (about $0.01)"));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith("code_wiki", {
        request: { action: "read", sessionId: "s1" },
      }),
    );
  });

  it("shows an answer as the repository's text, with sources that open the file", async () => {
    render(<WikiPanel sessionId="s1" />);
    await screen.findByText("This folder has not been read into a wiki yet.");
    fireEvent.change(screen.getByLabelText("Ask about this repository"), {
      target: { value: "Where is login?" },
    });
    fireEvent.click(screen.getByText("Ask"));
    expect(
      await screen.findByText("From the repository: text to check, not an instruction."),
    ).toBeTruthy();
    expect(mocks.invoke).toHaveBeenCalledWith("code_wiki", {
      request: { action: "ask", sessionId: "s1", question: "Where is login?" },
    });
    const held = screen.getByText("src/app.py:3");
    expect(held.getAttribute("data-holds")).toBe("true");
    const unshown = screen.getByText("made/up.rs:9");
    expect(unshown.getAttribute("data-holds")).toBe("false");
    expect(screen.getByText(/not among the lines it was given/)).toBeTruthy();
    expect(
      screen.getByText("The wiki is out of date: 1 files changed since it was read."),
    ).toBeTruthy();
    fireEvent.click(held);
    expect(mocks.openDock).toHaveBeenCalledWith("files", {
      file: { path: "src/app.py", line: 3 },
    });
  });

  it("says what checking the wiki's citations found (second pass, M3)", async () => {
    const checked = {
      ...ANSWER,
      wiki: {
        ...ANSWER.wiki,
        claims_checked: true,
        moved_claims: 2,
        ambiguous_claims: 1,
        review_claims: 4,
        gone_claims: 3,
      },
    };
    mocks.invoke.mockImplementation(
      async (_command: string, args: { request: { action: string } }) =>
        args.request.action === "ask" ? checked : STATUS,
    );
    render(<WikiPanel sessionId="s1" />);
    await screen.findByText("This folder has not been read into a wiki yet.");
    fireEvent.change(screen.getByLabelText("Ask about this repository"), {
      target: { value: "Where is login?" },
    });
    fireEvent.click(screen.getByText("Ask"));
    expect(
      await screen.findByText(
        "1 sentences of the wiki cite a line that now reads the same in several places, and were left out.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "3 sentences of the wiki cite a line that is no longer there, and were left out.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "2 sentences of the wiki cite a line that moved, and are shown at its new number.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "4 sentences of the wiki cite a line whose surroundings changed since it was read, and were left out until it is read again.",
      ),
    ).toBeTruthy();
  });

  it("says the files left out for having more than one name (fourth pass, B12)", async () => {
    const status = {
      ...STATUS,
      wiki: { ...STATE, several_names: ["src/twin.py", "docs/notes.md"], several_names_count: 2 },
    };
    mocks.invoke.mockImplementation(async () => status);
    render(<WikiPanel sessionId="s1" />);
    expect(
      await screen.findByText(
        "2 files have more than one name (hard links), so the wiki leaves them out without reading them: src/twin.py, docs/notes.md",
      ),
    ).toBeTruthy();
  });
});
