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

const semicolons = {
  type: "instruction" as const,
  kind: "never" as const,
  object: "semicolons in migration comments",
};

const pending: LearnedProposal = {
  id: "r-1",
  rule: semicolons,
  proposed: semicolons,
  why: "The person said so.",
  from: [origin("comment", "src-tauri/migrations/092.sql")],
  basis: "comment",
  state: "pending",
  edited: false,
};

const shown = "Never: “semicolons in migration comments”.";

describe("learned rules", () => {
  beforeEach(() => invoke.mockReset());

  it("says a permission rule as the restriction it is", () => {
    expect(
      learnedRuleText({
        type: "permission",
        tool: "terminal",
        pattern: "npm install *",
        action: "deny",
      }),
    ).toBe("Never run npm install *");
    expect(
      learnedRuleText({ type: "permission", tool: "write_file", pattern: "*.lock", action: "ask" }),
    ).toBe("Ask before writing *.lock");
  });

  it("says an instruction exactly as Rust writes it in AGENTS.md, in a restrictive shape", () => {
    expect(learnedRuleText(semicolons)).toBe(shown);
    expect(learnedRuleText({ type: "instruction", kind: "ask_before", object: "git push" })).toBe(
      "Ask the person first, before: “git push”.",
    );
    expect(learnedRuleText({ type: "instruction", kind: "avoid", object: "console.log" })).toBe(
      "Avoid: “console.log”.",
    );
    expect(
      learnedRuleText({ type: "instruction", kind: "prefer", object: "pnpm", over: "npm" }),
    ).toBe("Prefer “pnpm” to “npm”.");
    expect(
      learnedRuleText({ type: "instruction", kind: "always", object: "goes through t()" }),
    ).toBe("Always: “goes through t()”.");
  });

  it("attributes a rule to a comment only when Rust does", () => {
    expect(learnedOriginText({ basis: "comment", from: [origin("comment", "a.ts")] })).toBe(
      "From your comment on a.ts.",
    );
    expect(
      learnedOriginText({
        basis: "reverts",
        from: [origin("revert", "a.ts"), origin("revert", "b.ts")],
      }),
    ).toBe("From 2 parts you reverted.");
    // Reverts alone are never "your comment", whatever the gestures say.
    expect(
      learnedOriginText({
        basis: "reverts",
        from: [origin("fix_request", "a.ts"), origin("revert", "b.ts")],
      }),
    ).toBe("From 2 parts you reverted.");
  });

  it("says that accepting writes AGENTS.md and asks for the folder's trust again", async () => {
    const permission: LearnedProposal = {
      ...pending,
      id: "r-2",
      rule: { type: "permission", tool: "terminal", pattern: "npm install *", action: "deny" },
      proposed: { type: "permission", tool: "terminal", pattern: "npm install *", action: "deny" },
    };
    invoke.mockResolvedValue([pending, permission]);
    render(createElement(LearnedRules, { sessionId: "chat-1" }));
    await screen.findByText(shown);
    expect(screen.getByRole("button", { name: "Accept and write AGENTS.md" })).toBeTruthy();
    expect(
      screen.getByText(
        "Accepting writes this line into AGENTS.md. Sub Rosa then asks again whether you trust this folder, as for any change to that file.",
      ),
    ).toBeTruthy();
    // A permission rule writes no file: its button says only "Accept".
    expect(screen.getAllByRole("button", { name: "Accept" })).toHaveLength(1);
  });

  it("says when the chat a rule comes from was deleted, and keeps the rule", async () => {
    invoke.mockResolvedValue([
      {
        ...pending,
        state: "accepted",
        written: "AGENTS.md",
        from: [{ ...origin("comment", "a.sql"), run_gone: true }],
      },
    ]);
    render(createElement(LearnedRules, { sessionId: "chat-1" }));
    await screen.findByText("The chat this rule comes from was deleted. The rule stays in force.");
    expect(screen.getByText(shown)).toBeTruthy();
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
    await screen.findByText(shown);
    // Only the list was asked for: no answer was sent by showing it.
    const asked = invoke.mock.calls.filter((call) => call[0] === "code_learned_rules");
    expect(asked.map((call) => call[1].request.action)).toEqual(["list"]);
    fireEvent.click(screen.getByRole("button", { name: "Accept and write AGENTS.md" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("code_learned_rules", {
        request: { action: "answer", sessionId: "chat-1", id: "r-1", answer: "accept" },
      }),
    );
    await screen.findByText(
      "Accepted, written in AGENTS.md. Sub Rosa asks again whether you trust this folder.",
    );
  });

  it("sends an edit as the person wrote it, and a refusal as a refusal", async () => {
    invoke.mockResolvedValue([pending]);
    render(createElement(LearnedRules, { sessionId: "chat-1" }));
    await screen.findByText(shown);
    fireEvent.click(screen.getByRole("button", { name: "Refuse" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("code_learned_rules", {
        request: { action: "answer", sessionId: "chat-1", id: "r-1", answer: "refuse" },
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    fireEvent.change(screen.getByRole("combobox", { name: "What the agent does" }), {
      target: { value: "prefer" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "What it applies to, in your words" }), {
      target: { value: "plain comments" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "What it is preferred to" }), {
      target: { value: "semicolons" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Accept and write AGENTS.md" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("code_learned_rules", {
        request: {
          action: "answer",
          sessionId: "chat-1",
          id: "r-1",
          answer: "edit",
          rule: {
            type: "instruction",
            kind: "prefer",
            object: "plain comments",
            over: "semicolons",
          },
        },
      }),
    );
  });
});
