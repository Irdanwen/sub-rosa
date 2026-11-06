// Project trust (lot C3.2): the card that lists what a working folder brings
// opens by itself when the folder was never answered or changed, sends back
// the fingerprint it showed, and never offers trust for a folder that cannot
// be checked in full.

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

import { ProjectTrust } from "../components/code/ProjectTrust";
import type { ProjectTrustStatus } from "../lib/code/project-trust";
import { itemEffect, needsAnswer } from "../lib/code/project-trust";
import { ruleApprovalDescription } from "../lib/code/rule-approval";

const FOLDER = "/Users/me/project";

function status(state: ProjectTrustStatus["state"], incomplete?: string): ProjectTrustStatus {
  return {
    folder: FOLDER,
    state,
    inventory: {
      fingerprint: "f1",
      incomplete: incomplete ?? null,
      items: [
        { kind: "instructions", path: "AGENTS.md", entry: "file", details: [] },
        {
          kind: "hooks",
          path: ".claude/settings.json",
          entry: "file",
          details: ["PreToolUse: ./check.sh"],
        },
        { kind: "instructions", path: "CLAUDE.md", entry: "link", details: ["-> /etc/x"] },
      ],
    },
  };
}

let current: ProjectTrustStatus = status("unknown");

beforeEach(() => {
  current = status("unknown");
  mocks.invoke.mockReset();
  mocks.invoke.mockImplementation(
    async (command: string, args: { request: { choice?: string } }) => {
      if (command === "code_project_trust_status") return current;
      if (command === "code_project_trust_decide") {
        current = status(args.request.choice === "trusted" ? "trusted" : "read_only");
        return current;
      }
      throw new Error(`unexpected ${command}`);
    },
  );
});

describe("project trust", () => {
  it("opens the card for a folder never answered and lists what it brings", async () => {
    render(<ProjectTrust folder={FOLDER} />);
    expect(await screen.findByRole("dialog")).toBeTruthy();
    expect(screen.getByText(".claude/settings.json")).toBeTruthy();
    expect(screen.getByText("PreToolUse: ./check.sh")).toBeTruthy();
    expect(screen.getByText("A link: Sub Rosa does not follow it.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Trust this folder" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(mocks.invoke).toHaveBeenCalledWith("code_project_trust_decide", {
      request: { folder: FOLDER, fingerprint: "f1", choice: "trusted" },
    });
    expect(screen.getByRole("button", { name: /Trusted folder/ })).toBeTruthy();
  });

  it("keeps a folder read only", async () => {
    render(<ProjectTrust folder={FOLDER} />);
    fireEvent.click(await screen.findByRole("button", { name: "Read only" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(mocks.invoke).toHaveBeenCalledWith("code_project_trust_decide", {
      request: { folder: FOLDER, fingerprint: "f1", choice: "read_only" },
    });
  });

  it("does not open by itself for an answered folder", async () => {
    current = status("trusted");
    render(<ProjectTrust folder={FOLDER} />);
    expect(await screen.findByRole("button", { name: /Trusted folder/ })).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("asks again when the folder changed", async () => {
    current = status("changed");
    render(<ProjectTrust folder={FOLDER} />);
    expect(await screen.findByRole("dialog")).toBeTruthy();
    expect(screen.getByText(/changed since you answered, so Sub Rosa asks again/)).toBeTruthy();
  });

  it("never offers trust for a folder it cannot check in full", async () => {
    current = status("incomplete", "file_too_large");
    render(<ProjectTrust folder={FOLDER} />);
    fireEvent.click(await screen.findByRole("button", { name: /Read only/ }));
    const trust = (await screen.findByRole("button", {
      name: "Trust this folder",
    })) as HTMLButtonElement;
    expect(trust.disabled).toBe(true);
  });

  it("shows nothing for a folder that brings nothing", async () => {
    current = { ...status("empty"), inventory: { fingerprint: "e", items: [] } };
    const { container } = render(<ProjectTrust folder={FOLDER} />);
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalled());
    expect(container.textContent).toBe("");
  });

  it("words each kind and knows when to ask", () => {
    expect(needsAnswer("unknown")).toBe(true);
    expect(needsAnswer("changed")).toBe(true);
    expect(needsAnswer("read_only")).toBe(false);
    expect(itemEffect("mcp")).toMatch(/only in a trusted folder/);
  });

  it("says on a rule's card when the project's rules file counts", () => {
    const card = (extra: Record<string, unknown>) =>
      `subrosa-rule-approval ${JSON.stringify({ tool: "terminal", command: "x", subcommands: [], ...extra })}`;
    expect(ruleApprovalDescription(card({ project_rules: ".subrosa/rules.json" }))).toMatch(
      /not read until you trust the project/,
    );
    expect(ruleApprovalDescription(card({ project_rules_read: ".subrosa/rules.json" }))).toMatch(
      /its own rules file counts after yours/,
    );
  });
});
