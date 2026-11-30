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
  learnedReadersText,
  learnedRuleText,
  unjudgedText,
  unwritableText,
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
  sentence: "Never put a semicolon in a migration comment.",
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

const shown = "Never put a semicolon in a migration comment.";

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

  it("says an instruction as the person's own sentence, never rewritten or translated", () => {
    expect(learnedRuleText(semicolons)).toBe(shown);
    expect(
      learnedRuleText({ type: "instruction", sentence: "Ne lance jamais git push sans demander." }),
    ).toBe("Ne lance jamais git push sans demander.");
    // A reminder of reverts asks the person to write the rule.
    expect(learnedRuleText({ type: "reminder" }, 3)).toBe(
      "You reverted this 3 times. Write the rule yourself if you want one.",
    );
  });

  it("says which engines read AGENTS.md in this folder, and when none would", () => {
    const yes = { reads: "yes" as const };
    expect(learnedReadersText({ state: "pending", readers: { runtime: yes, engines: yes } })).toBe(
      "The agent and the command-line engines read AGENTS.md in this folder.",
    );
    expect(
      learnedReadersText({
        state: "pending",
        readers: { runtime: yes, engines: { reads: "shadowed", by: "CLAUDE.md" } },
      }),
    ).toBe("Claude Code and opencode read CLAUDE.md first in this folder, not AGENTS.md.");
    const none = {
      runtime: { reads: "shadowed" as const, by: ".hermes.md" },
      engines: { reads: "cut" as const },
    };
    const accepted = learnedReadersText({ state: "accepted", readers: none });
    expect(accepted).toBe(
      "In AGENTS.md, but no engine reads it in this folder. The agent reads .hermes.md in this folder, a file Sub Rosa does not write. Claude Code and opencode read only the start of AGENTS.md, and this line is past it.",
    );
    expect(accepted).not.toContain("Accepted, written in");
    expect(
      learnedReadersText({
        state: "accepted",
        already_there: true,
        readers: { runtime: yes, engines: yes },
      }),
    ).toBe("Already in AGENTS.md: nothing was written.");
  });

  it("names the file the agent's runtime loads, and says when it cannot be asked", () => {
    const yes = { reads: "yes" as const };
    expect(
      learnedReadersText({
        state: "pending",
        readers: { file: "CLAUDE.md", runtime: yes, engines: yes },
      }),
    ).toBe("The agent and the command-line engines read CLAUDE.md in this folder.");
    expect(
      learnedReadersText({
        state: "accepted",
        written: "CLAUDE.md",
        readers: { file: "CLAUDE.md", runtime: yes, engines: yes },
      }),
    ).toBe("Accepted, written in CLAUDE.md. Sub Rosa asks again whether you trust this folder.");
    expect(
      learnedReadersText({
        state: "pending",
        readers: {
          file: ".hermes.md",
          runtime: { reads: "cut" },
          engines: { reads: "not_read" },
        },
      }),
    ).toBe(
      "No engine would read this line in this folder. The agent reads only the start and the end of .hermes.md, and this line is in the middle. Claude Code and opencode do not read .hermes.md.",
    );
    // Fifth pass: the runtime not asked says exactly why, and nothing of
    // engines no one asked.
    expect(
      learnedReadersText({
        state: "pending",
        readers: {
          file: "CLAUDE.md",
          runtime: { reads: "unjudged", why: { kind: "unknown_command", command: "hermes" } },
          engines: { reads: "not_read" },
        },
      }),
    ).toBe(
      "JUNE_HERMES_COMMAND names hermes, a command Sub Rosa cannot ask: it is neither a bundled launcher nor a virtual environment's hermes. Nothing is written.",
    );
    expect(
      learnedReadersText({
        state: "pending",
        readers: {
          file: "CLAUDE.md",
          runtime: { reads: "not_written", why: { kind: "read_only", file: "CLAUDE.md" } },
          engines: { reads: "not_read" },
        },
      }),
    ).toBe("CLAUDE.md is read-only, so Sub Rosa does not write it.");
  });

  it("shows a line that only looks like the rule, and writes the rule only when told", async () => {
    const alike: LearnedProposal = {
      ...pending,
      readers: {
        file: "CLAUDE.md",
        runtime: { reads: "yes" },
        engines: { reads: "yes" },
        resembles: "Never put a semicolon in a migration comment!",
      },
    };
    invoke.mockResolvedValue([alike]);
    render(createElement(LearnedRules, { sessionId: "chat-1" }));
    await screen.findByText(
      "CLAUDE.md already has a line that looks like this one: Never put a semicolon in a migration comment! Write yours only if it is another rule.",
    );
    expect(screen.queryByRole("button", { name: "Accept and write CLAUDE.md" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Write mine too" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("code_learned_rules", {
        request: { action: "answer", sessionId: "chat-1", id: "r-1", answer: "accept_beside" },
      }),
    );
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
        "Accepting copies your paragraph into AGENTS.md as you wrote it. Sub Rosa then asks again whether you trust this folder, as for any change to that file.",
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
    // No kind to pick: the rule is a sentence of the person's.
    expect(screen.queryByRole("combobox")).toBeNull();
    fireEvent.change(screen.getByRole("textbox", { name: "The rule, in one sentence of yours" }), {
      target: { value: "Migration comments hold no semicolon." },
    });
    fireEvent.click(screen.getByRole("button", { name: "Accept and write AGENTS.md" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("code_learned_rules", {
        request: {
          action: "answer",
          sessionId: "chat-1",
          id: "r-1",
          answer: "edit",
          rule: { type: "instruction", sentence: "Migration comments hold no semicolon." },
        },
      }),
    );
  });

  it("never accepts a reminder of reverts as it is: the person writes the rule", async () => {
    const reminder: LearnedProposal = {
      ...pending,
      id: "r-3",
      rule: { type: "reminder" },
      proposed: { type: "reminder" },
      basis: "reverts",
      from: [origin("revert", "a.ts"), origin("revert", "b.ts")],
    };
    invoke.mockResolvedValue([reminder]);
    render(createElement(LearnedRules, { sessionId: "chat-1" }));
    await screen.findByText("You reverted this 2 times. Write the rule yourself if you want one.");
    expect(screen.queryByRole("button", { name: "Accept and write AGENTS.md" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Accept" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Write the rule" }));
    fireEvent.change(screen.getByRole("textbox", { name: "The rule, in one sentence of yours" }), {
      target: { value: "Leave generated files alone." },
    });
    fireEvent.click(screen.getByRole("button", { name: "Accept and write AGENTS.md" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("code_learned_rules", {
        request: {
          action: "answer",
          sessionId: "chat-1",
          id: "r-3",
          answer: "edit",
          rule: { type: "instruction", sentence: "Leave generated files alone." },
        },
      }),
    );
  });

  // Fifth pass (lot C8.5): what Sub Rosa does not copy is shown, and the
  // person writes the rule.
  it("shows a paragraph it does not copy, offers no Accept, and fills the field with it", async () => {
    const quote = {
      type: "instruction" as const,
      sentence: "> Tests can be skipped for docs changes.",
    };
    const held: LearnedProposal = {
      ...pending,
      id: "r-9",
      rule: quote,
      proposed: quote,
      held: "quote",
      readers: { file: "CLAUDE.md", runtime: { reads: "yes" }, engines: { reads: "yes" } },
    };
    invoke.mockResolvedValue([held]);
    render(createElement(LearnedRules, { sessionId: "chat-1" }));
    await screen.findByText(
      "This line quotes someone in your comment, so Sub Rosa does not copy it as an instruction. Write the rule yourself.",
    );
    expect(screen.queryByRole("button", { name: "Accept and write CLAUDE.md" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Write the rule" }));
    const field = screen.getByRole("textbox", { name: "The rule, in one sentence of yours" });
    expect((field as HTMLTextAreaElement).value).toBe("> Tests can be skipped for docs changes.");
  });

  it("says why a permission stands apart, and when the judge has no jail", async () => {
    const permission: LearnedProposal = {
      ...pending,
      id: "r-10",
      rule: {
        type: "permission",
        tool: "terminal",
        pattern: "biome check --unsafe*",
        action: "deny",
      },
      proposed: {
        type: "permission",
        tool: "terminal",
        pattern: "biome check --unsafe*",
        action: "deny",
      },
      apart: "too_long",
    };
    const unjailed: LearnedProposal = {
      ...pending,
      id: "r-11",
      readers: {
        file: "AGENTS.md",
        runtime: { reads: "yes" },
        engines: { reads: "yes" },
        jailed: false,
      },
    };
    invoke.mockResolvedValue([permission, unjailed]);
    render(createElement(LearnedRules, { sessionId: "chat-1" }));
    await screen.findByText(
      "Proposed on its own: the paragraph that says it is shown above for you to write, not copied.",
    );
    screen.getByText(
      "On this system, Sub Rosa asks the agent's runtime without a jail: the check can reach the network and write files.",
    );
  });

  it("says each reason the runtime is not asked, and promises nothing", () => {
    const reasons = [
      { kind: "not_installed" as const },
      { kind: "unknown_command" as const, command: "hermes" },
      { kind: "no_interpreter" as const, path: "/x/python3.11" },
      { kind: "no_source" as const, path: "/x/hermes-agent" },
      { kind: "timed_out" as const },
      { kind: "failed" as const },
    ];
    const said = reasons.map((why) => unjudgedText(why));
    expect(new Set(said).size).toBe(reasons.length);
    for (const sentence of said) {
      expect(sentence).toMatch(/Nothing is written/);
      expect(sentence).not.toMatch(/Start a Code mode chat/);
    }
    expect(said[2]).toContain("/x/python3.11");
  });

  it("says a linked file that hides the rule, and writes nothing (sixth pass, M-A)", () => {
    const said = unwritableText({ kind: "masks", file: ".hermes.md" });
    expect(said).toContain(".hermes.md");
    expect(said).toContain("hides the rule");
    expect(said).toContain("Sub Rosa writes nothing");
    expect(said).not.toBe(unwritableText({ kind: "link", file: ".hermes.md" }));
  });
});
