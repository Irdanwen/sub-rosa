// Rules learned from the person's review (lot C8.5, ADR-0145): proposed in
// the review, never in force before the person accepts them. Rust records,
// admits and keeps; the window shows each proposal, where it comes from, and
// sends the person's answer.

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createElement } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

import { LearnedRules } from "../components/code/review/LearnedRules";
import {
  type LearnedProposal,
  learnFromFixRequest,
  learnedOriginText,
  learnedRuleText,
} from "../lib/code/learned-rules";

const origin = (gesture: "revert" | "comment" | "fix_request", path: string) => ({
  signal: `s-${path}`,
  run_id: "run-1",
  gesture,
  at: "2026-11-28T10:00:00Z",
  path,
  part_print: "0".repeat(64),
});

const pending: LearnedProposal = {
  id: "r-1",
  rule: { kind: "instruction", text: "In migrations, comments contain no semicolons." },
  proposed: { kind: "instruction", text: "In migrations, comments contain no semicolons." },
  why: "The person said so.",
  from: [origin("comment", "src-tauri/migrations/092.sql")],
  state: "pending",
  edited: false,
};

describe("learned rules", () => {
  beforeEach(() => invoke.mockReset());

  it("says a permission rule as the restriction it is", () => {
    expect(
      learnedRuleText({
        kind: "permission",
        tool: "terminal",
        pattern: "npm install *",
        action: "deny",
      }),
    ).toBe("Never run npm install *");
    expect(
      learnedRuleText({ kind: "permission", tool: "write_file", pattern: "*.lock", action: "ask" }),
    ).toBe("Ask before writing *.lock");
  });

  it("says where a rule comes from", () => {
    expect(learnedOriginText([origin("comment", "a.ts")])).toBe("From your comment on a.ts.");
    expect(learnedOriginText([origin("revert", "a.ts"), origin("revert", "b.ts")])).toBe(
      "From 2 parts you reverted.",
    );
  });

  it("records the comments sent with Ask for a fix as the person's words", async () => {
    invoke.mockResolvedValue([]);
    await learnFromFixRequest("chat-1", [
      {
        path: "a.ts",
        header: "@@ -1 +1 @@",
        lines: { start: 1, end: 1 },
        excerpt: "+let x: any;",
        text: "Never use any.",
      },
    ]);
    expect(invoke).toHaveBeenCalledWith("code_learned_rules", {
      request: {
        action: "note",
        sessionId: "chat-1",
        noted: [
          {
            gesture: "fix_request",
            path: "a.ts",
            words: "Never use any.",
            part: "@@ -1 +1 @@\n+let x: any;",
          },
        ],
      },
    });
  });

  it("applies nothing until the person answers, then sends that answer", async () => {
    invoke.mockImplementation((_command: string, args?: { request?: { action?: string } }) =>
      Promise.resolve(
        args?.request?.action === "list"
          ? [pending]
          : [{ ...pending, state: "accepted", written: "AGENTS.md" }],
      ),
    );
    render(createElement(LearnedRules, { sessionId: "chat-1" }));
    await screen.findByText("In migrations, comments contain no semicolons.");
    // Only the list was asked for: no answer was sent by showing it.
    const asked = invoke.mock.calls.filter((call) => call[0] === "code_learned_rules");
    expect(asked.map((call) => call[1].request.action)).toEqual(["list"]);
    fireEvent.click(screen.getByRole("button", { name: "Accept" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("code_learned_rules", {
        request: { action: "answer", sessionId: "chat-1", id: "r-1", answer: "accept" },
      }),
    );
    await screen.findByText("Accepted, written in AGENTS.md.");
  });

  it("sends an edit as the person wrote it, and a refusal as a refusal", async () => {
    invoke.mockResolvedValue([pending]);
    render(createElement(LearnedRules, { sessionId: "chat-1" }));
    await screen.findByText("In migrations, comments contain no semicolons.");
    fireEvent.click(screen.getByRole("button", { name: "Refuse" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("code_learned_rules", {
        request: { action: "answer", sessionId: "chat-1", id: "r-1", answer: "refuse" },
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    fireEvent.change(screen.getByRole("textbox"), {
      target: { value: "Migration comments never hold a semicolon." },
    });
    fireEvent.click(screen.getByRole("button", { name: "Accept as written" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("code_learned_rules", {
        request: {
          action: "answer",
          sessionId: "chat-1",
          id: "r-1",
          answer: "edit",
          rule: { kind: "instruction", text: "Migration comments never hold a semicolon." },
        },
      }),
    );
  });
});
