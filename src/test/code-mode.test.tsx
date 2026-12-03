// Code mode (ADR-0090): the session bar's buttons, the review panel's keep and
// revert, and the block the agent is told with each message.

import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

import { CodeModeControls, NewChatCodeModeToggle } from "../components/agent/CodeModeControls";
import { ComposerModes, withModeContext } from "../components/agent/ComposerModes";
import { CodeReviewPanel } from "../components/agent/CodeReviewPanel";
import { forgetSessionWorkingDir } from "../lib/agent-session-working-dir";
import { PLAN_MODE_NOTE } from "../lib/code/modes";
import { matchProjectCommands } from "../lib/code/project-commands";
import {
  adoptCodeModeDraft,
  type CodeReviewChanges,
  type CodeReviewStatus,
  codeModeDraftFor,
  codeModeStartFailure,
  diffLineKind,
  type FileChange,
  setCodeModeDraft,
  setCodeModeDraftPlan,
  startCodeMode,
  withCodeContext,
} from "../lib/code-mode";

const FOLDER = "/Users/me/project";
const ON: CodeReviewStatus = {
  active: true,
  folder: FOLDER,
  base: "git",
  startedAt: "2026-10-08T10:00:00Z",
};

let status: CodeReviewStatus = { active: false };
let trustState = "trusted";
let changes: FileChange[] = [];
const calls: [string, unknown][] = [];
let extra: Partial<CodeReviewChanges> = {};

function change(path: string, extra: Partial<FileChange> = {}): FileChange {
  return {
    path,
    status: "modified",
    diff: `--- a/${path}\n+++ b/${path}\n@@ -1 +1 @@\n-old\n+new\n`,
    additions: 1,
    deletions: 1,
    binary: false,
    revertible: true,
    truncated: false,
    ...extra,
  };
}

beforeEach(() => {
  trustState = "trusted";
  extra = {};
  setCodeModeDraft(null);
  status = { active: false };
  changes = [];
  calls.length = 0;
  mocks.invoke.mockReset();
  mocks.invoke.mockImplementation(
    async (
      command: string,
      args: { request?: { path?: string; folder?: string; sessionId?: string | null } } = {},
    ) => {
      calls.push([command, args]);
      switch (command) {
        // The block is Rust's (src-tauri/src/code/prompts/); this stands in
        // for its first line.
        case "code_prompt_block":
          return {
            block: `Code mode is on for this chat. The working folder ${args.request?.folder} is the code project.`,
            model: "kimi-k2-7-code",
            family: "kimi",
            editFormat: "replace",
            version: "code-prompt-v10",
          };
        case "code_review_status":
          return status;
        case "code_auto_person_said":
          return undefined;
        case "code_project_trust_status":
          return { state: trustState, inventory: { fingerprint: "f1", items: [] } };
        case "code_project_commands":
          return {
            trusted: true,
            commands: [
              {
                name: "review",
                description: "Review",
                source: ".claude/commands/review.md",
                params: [],
                subtask: false,
                runs: [],
              },
            ],
          };
        case "code_references_list":
          return { trusted: true, references: [] };
        case "code_review_start":
          status = ON;
          return status;
        case "code_review_stop":
          status = { active: false };
          return undefined;
        case "code_review_changes":
          return { status, changes, truncated: false, ...extra };
        case "code_review_keep":
        case "code_review_revert":
          changes = changes.filter((c) => c.path !== args.request?.path);
          return undefined;
        default:
          throw new Error(`unexpected ${command}`);
      }
    },
  );
});

describe("the agent's context", () => {
  it("is added only in Code mode on the chat's folder", async () => {
    expect(await withCodeContext("Fix the bug", "s1", FOLDER)).toBe("Fix the bug");
    status = ON;
    const text = await withCodeContext("Fix the bug", "s1", FOLDER);
    expect(text).toContain(
      "Fix the bug\n\n--- Attached Context ---\n\nCode mode is on for this chat.",
    );
    expect(text).toContain(FOLDER);
    // A message about to be sent has the app follow the chat's run.
    expect(calls).toContainEqual([
      "code_review_status",
      { request: { sessionId: "s1", follow: true } },
    ]);
    // A turn sent without typed words is nobody's (C8.1 pass 5, N1'): no
    // `<person>`, never the whole text as the person's.
    expect(calls).toContainEqual([
      "code_auto_person_said",
      { request: { sessionId: "s1", text: "Fix the bug", typed: "" } },
    ]);
    // The person's words are recorded by the app before the turn goes
    // (C8.1 pass 2, D1): the auto mode never reads them from the runtime.
    await withCodeContext("Fix the bug", "s1", FOLDER, "Fix the bug");
    expect(calls).toContainEqual([
      "code_auto_person_said",
      { request: { sessionId: "s1", text: "Fix the bug", typed: "Fix the bug" } },
    ]);
    // What the person typed goes apart from what the window submits (C8.1
    // pass 3, N1): a command's expansion is never their words.
    await withCodeContext("Fix the issue below.\n\n@ISSUE.md text", "s1", FOLDER, "/fix-issue");
    expect(calls).toContainEqual([
      "code_auto_person_said",
      {
        request: {
          sessionId: "s1",
          text: "Fix the issue below.\n\n@ISSUE.md text",
          typed: "/fix-issue",
        },
      },
    ]);
    // Asked for the chat's own model: Rust reads it from the session.
    expect(calls).toContainEqual([
      "code_prompt_block",
      { request: { sessionId: "s1", folder: FOLDER } },
    ]);
    // Another folder, or no chat yet, leaves the message alone.
    expect(await withCodeContext("x", "s1", "/elsewhere")).toBe("x");
    expect(await withCodeContext("x", null, FOLDER)).toBe("x");
    // An existing context block is extended, not repeated.
    const again = await withCodeContext("x\n\n--- Attached Context ---\n\nproject", "s1", FOLDER);
    expect(again.match(/Attached Context/g)).toHaveLength(1);
    // Code mode unknown: the message is left alone.
    mocks.invoke.mockRejectedValueOnce(new Error("gone"));
    expect(await withCodeContext("y", "s1", FOLDER)).toBe("y");
    // In Code mode, a block that cannot be had fails closed: the note on the
    // folder's instruction files goes all the same (lot C3.2).
    const original = mocks.invoke.getMockImplementation();
    mocks.invoke.mockImplementation(async (command: string, args: unknown) => {
      if (command === "code_prompt_block") throw new Error("gone");
      return original?.(command, args);
    });
    const failed = await withCodeContext("y", "s1", FOLDER);
    expect(failed.startsWith("y\n\n--- Attached Context ---")).toBe(true);
    expect(failed).toContain("Instruction files not approved");
    mocks.invoke.mockImplementation(original ?? (async () => undefined));
  });

  it("colours diff lines by their mark", () => {
    expect(["+++ b/a", "--- a/a", "@@ -1 +1 @@", "+x", "-y", " z"].map(diffLineKind)).toEqual([
      "header",
      "header",
      "hunk",
      "add",
      "remove",
      "context",
    ]);
  });
});

describe("the session bar", () => {
  it("turns Code mode on for the chat's folder, then offers the review", async () => {
    render(<CodeModeControls sessionId="s1" workingDir={FOLDER} />);
    const code = await screen.findByRole("button", { name: "Code" });
    expect(code.getAttribute("aria-pressed")).toBe("false");
    expect(screen.queryByRole("button", { name: "Review changes" })).toBeNull();
    fireEvent.click(code);
    await waitFor(() =>
      expect(calls).toContainEqual([
        "code_review_start",
        { request: { sessionId: "s1", folder: FOLDER, mode: null } },
      ]),
    );
    expect(await screen.findByRole("button", { name: "Review changes" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Code" }).getAttribute("aria-pressed")).toBe("true");
  });

  it("forgets a deleted chat's record", async () => {
    forgetSessionWorkingDir("s9");
    await waitFor(() =>
      expect(calls).toContainEqual(["code_review_stop", { request: { sessionId: "s9" } }]),
    );
  });
});

describe("a new chat", () => {
  it("offers a trusted folder's commands once Code mode is chosen, and lets them go (L18)", async () => {
    const { unmount } = render(<NewChatCodeModeToggle workingDir={FOLDER} />);
    // Code mode not chosen: the folder is not read.
    await new Promise((done) => setTimeout(done, 20));
    expect(calls.some(([command]) => command === "code_project_trust_status")).toBe(false);
    expect(calls.some(([command]) => command === "code_project_commands")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Code" }));
    await waitFor(() => expect(matchProjectCommands("re").map((c) => c.name)).toEqual(["review"]));
    expect(calls).toContainEqual([
      "code_project_commands",
      { request: { folder: FOLDER, sessionId: "" } },
    ]);
    // Leaving the new chat forgets them.
    unmount();
    expect(matchProjectCommands("")).toEqual([]);
    setCodeModeDraft(null);
  });

  it("offers nothing for a folder not trusted yet (L18)", async () => {
    trustState = "unknown";
    render(<NewChatCodeModeToggle workingDir={FOLDER} />);
    fireEvent.click(screen.getByRole("button", { name: "Code" }));
    await waitFor(() =>
      expect(calls.some(([command]) => command === "code_project_trust_status")).toBe(true),
    );
    await new Promise((done) => setTimeout(done, 20));
    expect(calls.some(([command]) => command === "code_project_commands")).toBe(false);
    expect(matchProjectCommands("")).toEqual([]);
    setCodeModeDraft(null);
  });

  it("offers Code mode on the folder chosen before the first message", () => {
    render(<NewChatCodeModeToggle workingDir={FOLDER} />);
    const code = screen.getByRole("button", { name: "Code" });
    expect(code.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(code);
    expect(code.getAttribute("aria-pressed")).toBe("true");
    expect(codeModeDraftFor(FOLDER)).toBe(true);
    expect(codeModeDraftFor("/elsewhere")).toBe(false);
    fireEvent.click(code);
    expect(codeModeDraftFor(FOLDER)).toBe(false);
    // Nothing is recorded until the chat exists.
    expect(calls.some(([command]) => command === "code_review_start")).toBe(false);
  });

  it("starts a new chat in Plan when asked: its run is created in Plan (audit P2, M-4)", async () => {
    render(<NewChatCodeModeToggle workingDir={FOLDER} />);
    expect(screen.queryByRole("button", { name: "Plan first" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Code" }));
    const plan = screen.getByRole("button", { name: "Plan first" });
    expect(plan).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(plan);
    expect(plan).toHaveAttribute("aria-pressed", "true");
    const first = await withModeContext("Fix the flaky test", undefined, FOLDER);
    expect(first).toContain(PLAN_MODE_NOTE);
    await adoptCodeModeDraft("s9", FOLDER);
    expect(calls).toContainEqual([
      "code_review_start",
      { request: { sessionId: "s9", folder: FOLDER, mode: "plan" } },
    ]);
    // Spent with the choice: the next chat starts in Build unless asked.
    setCodeModeDraft(FOLDER);
    expect(await withModeContext("Next", undefined, FOLDER)).not.toContain(PLAN_MODE_NOTE);
    setCodeModeDraftPlan(false);
    setCodeModeDraft(null);
  });

  it("tells the agent with the first message, then records the start under the new chat", async () => {
    setCodeModeDraft(FOLDER);
    // No chat id yet: the block rides the first message, for that folder only.
    const first = await withModeContext("Add a test", undefined, FOLDER);
    expect(first).toContain(
      "Add a test\n\n--- Attached Context ---\n\nCode mode is on for this chat.",
    );
    expect(first).toContain(FOLDER);
    // No session yet: Rust answers for the chat default.
    expect(calls).toContainEqual([
      "code_prompt_block",
      { request: { sessionId: null, folder: FOLDER } },
    ]);
    expect(await withModeContext("Add a test", undefined, "/elsewhere")).toBe("Add a test");

    // The send created session s2: the start is recorded under it before the
    // message reaches the agent, and the choice is spent.
    await adoptCodeModeDraft("s2", FOLDER);
    expect(calls).toContainEqual([
      "code_review_start",
      { request: { sessionId: "s2", folder: FOLDER, mode: "build" } },
    ]);
    expect(codeModeDraftFor(FOLDER)).toBe(false);
    expect(await withModeContext("Next chat", undefined, FOLDER)).toBe("Next chat");

    // Its follow-ups carry the block from the record, like any chat in Code mode.
    localStorage.setItem("june.agent.sessionWorkingDirs", JSON.stringify({ s2: FOLDER }));
    expect(await withModeContext("And another", "s2")).toContain("Code mode is on");
  });

  it("starts nothing when the chat began on another folder, or without the choice", async () => {
    setCodeModeDraft(FOLDER);
    await adoptCodeModeDraft("s3", "/elsewhere");
    await adoptCodeModeDraft("s4", null);
    expect(calls.some(([command]) => command === "code_review_start")).toBe(false);
    expect(codeModeDraftFor(FOLDER)).toBe(false);
  });

  it("keeps a refused start for the session bar, which stays off", async () => {
    setCodeModeDraft(FOLDER);
    const fallback = mocks.invoke.getMockImplementation();
    mocks.invoke.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "code_review_start") throw { code: "x", message: "The folder is too large." };
      return fallback?.(command, args);
    });
    await adoptCodeModeDraft("s5", FOLDER);
    expect(codeModeStartFailure("s5")).toBe("The folder is too large.");
    render(<CodeModeControls sessionId="s5" workingDir={FOLDER} />);
    const code = await screen.findByRole("button", { name: "Code" });
    expect(code.getAttribute("aria-pressed")).toBe("false");
    expect(code.getAttribute("title")).toBe("The folder is too large.");
  });
});

describe("a slow first step", () => {
  it("says the timeline is being prepared after a moment, and stops saying it", async () => {
    vi.useFakeTimers();
    try {
      setCodeModeDraft(FOLDER);
      let finish: (value: CodeReviewStatus) => void = () => undefined;
      const fallback = mocks.invoke.getMockImplementation();
      mocks.invoke.mockImplementation((command: string, args?: unknown) => {
        if (command === "code_review_start") {
          return new Promise<CodeReviewStatus>((resolve) => {
            finish = resolve;
          });
        }
        return fallback?.(command, args);
      });
      render(<ComposerModes draft="" />);
      const started = adoptCodeModeDraft("s6", FOLDER);
      await vi.advanceTimersByTimeAsync(1000);
      expect(screen.queryByText("Preparing the timeline for this folder")).toBeNull();
      await vi.advanceTimersByTimeAsync(2500);
      expect(screen.getByRole("status").textContent).toBe("Preparing the timeline for this folder");
      finish(ON);
      await started;
      await vi.advanceTimersByTimeAsync(0);
      expect(screen.queryByText("Preparing the timeline for this folder")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("is said in the chat being prepared only, not in another one", async () => {
    vi.useFakeTimers();
    try {
      let finish: (value: CodeReviewStatus) => void = () => undefined;
      const fallback = mocks.invoke.getMockImplementation();
      mocks.invoke.mockImplementation((command: string, args?: unknown) => {
        if (command === "code_review_start") {
          return new Promise<CodeReviewStatus>((resolve) => {
            finish = resolve;
          });
        }
        return fallback?.(command, args);
      });
      render(
        <>
          <div data-testid="one">
            <ComposerModes chatId="s7" draft="" />
          </div>
          <div data-testid="other">
            <ComposerModes chatId="s8" draft="" />
          </div>
        </>,
      );
      const started = startCodeMode("s7", FOLDER);
      await vi.advanceTimersByTimeAsync(3500);
      expect(screen.getByTestId("one").textContent).toContain(
        "Preparing the timeline for this folder",
      );
      expect(screen.getByTestId("other").textContent).not.toContain(
        "Preparing the timeline for this folder",
      );
      finish(ON);
      await started;
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the review panel", () => {
  it("keeps, and reverts only after a second tap", async () => {
    status = ON;
    changes = [change("src/a.rs"), change("src/b.rs", { status: "added" })];
    render(<CodeReviewPanel sessionId="s1" folder={FOLDER} onClose={() => {}} />);
    expect(await screen.findByText("src/a.rs")).toBeTruthy();
    expect(
      screen.getByText("Compared with the folder as it was when Code mode started, using git."),
    ).toBeTruthy();
    expect(screen.getAllByText("+new")).toHaveLength(2);

    const [keepA] = screen.getAllByRole("button", { name: "Keep" });
    fireEvent.click(keepA);
    await waitFor(() => expect(screen.queryByText("src/a.rs")).toBeNull());
    expect(calls).toContainEqual([
      "code_review_keep",
      { request: { sessionId: "s1", path: "src/a.rs" } },
    ]);

    fireEvent.click(screen.getByRole("button", { name: "Revert" }));
    expect(calls.some(([command]) => command === "code_review_revert")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Revert this file?" }));
    await waitFor(() =>
      expect(screen.getByText("No changes since Code mode started.")).toBeTruthy(),
    );
    expect(calls).toContainEqual([
      "code_review_revert",
      { request: { sessionId: "s1", path: "src/b.rs" } },
    ]);
  });

  it("cannot revert a file it kept no copy of, and turns the mode off", async () => {
    status = ON;
    changes = [change("big.bin", { binary: true, diff: null, revertible: false })];
    const onClose = vi.fn();
    render(<CodeReviewPanel sessionId="s1" folder={FOLDER} onClose={onClose} />);
    expect(await screen.findByText("Too large to preview or revert.")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Revert" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    fireEvent.click(screen.getByRole("button", { name: "Turn Code mode off" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(calls).toContainEqual(["code_review_stop", { request: { sessionId: "s1" } }]);
  });

  it("asks before turning the mode off from a branch, and says what stops", async () => {
    status = { ...ON, fromFork: true };
    changes = [change("src/a.rs")];
    const onClose = vi.fn();
    render(<CodeReviewPanel sessionId="s1" folder={FOLDER} onClose={onClose} />);
    expect(await screen.findByText("src/a.rs")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Turn Code mode off" }));
    // Said BEFORE anything is sent: a dialog that names the run it stops.
    const dialog = await screen.findByRole("dialog");
    expect(dialog.textContent).toContain("for the chat this branch came from?");
    expect(dialog.textContent).toContain("Turning Code mode off stops that run");
    expect(dialog.textContent).toContain("the original chat leaves Code mode too");
    expect(calls.some(([command]) => command === "code_review_stop")).toBe(false);
    // Cancelling stops nothing.
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(calls.some(([command]) => command === "code_review_stop")).toBe(false);
    expect(onClose).not.toHaveBeenCalled();
    // Confirming does.
    fireEvent.click(screen.getByRole("button", { name: "Turn Code mode off" }));
    const again = await screen.findByRole("dialog");
    fireEvent.click(within(again).getByRole("button", { name: "Turn Code mode off" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(calls).toContainEqual(["code_review_stop", { request: { sessionId: "s1" } }]);
  });

  it("does not ask when the chat is not a branch", async () => {
    status = { ...ON, fromFork: false };
    changes = [change("src/a.rs")];
    const onClose = vi.fn();
    render(<CodeReviewPanel sessionId="s1" folder={FOLDER} onClose={onClose} />);
    expect(await screen.findByText("src/a.rs")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Turn Code mode off" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("names what the comparison does not hold, and unread global settings", async () => {
    status = ON;
    changes = [change("src/a.rs")];
    extra = {
      leftOut: [
        { path: "cache", why: "whole" },
        { path: "junk", why: "over_cap" },
      ],
      globalConfigUnread: true,
    };
    render(<CodeReviewPanel sessionId="s1" folder={FOLDER} onClose={() => {}} />);
    expect(
      await screen.findByText(
        "These are not in the comparison, so a change in them is not listed:",
      ),
    ).toBeTruthy();
    expect(screen.getByText("cache")).toBeTruthy();
    expect(screen.getByText("junk")).toBeTruthy();
    expect(
      screen.getByText(
        "Some of your global git settings could not be read, so files you ignore everywhere may be listed here.",
      ),
    ).toBeTruthy();
  });

  it("says when the list of what is left out is cut, and names nested repositories", async () => {
    status = ON;
    changes = [change("src/a.rs")];
    extra = {
      leftOut: Array.from({ length: 53 }, (_, index) => ({
        path: `junk${index}`,
        why: "not_added" as const,
      })),
      nestedRepositories: ["sub"],
    };
    render(<CodeReviewPanel sessionId="s1" folder={FOLDER} onClose={() => {}} />);
    expect(await screen.findByText("And 3 more, not listed here.")).toBeTruthy();
    expect(screen.queryByText("junk52")).toBeNull();
    expect(
      screen.getByText(
        "These folders are git repositories of their own, so nothing inside them is compared:",
      ),
    ).toBeTruthy();
    expect(screen.getByText("sub")).toBeTruthy();
  });

  it("says what a .git folder that is no repository means", async () => {
    status = ON;
    changes = [change("src/a.rs")];
    extra = { leftOut: [{ path: "d/.git", why: "inside_git" }] };
    render(<CodeReviewPanel sessionId="s1" folder={FOLDER} onClose={() => {}} />);
    expect(await screen.findByText("d/.git")).toBeTruthy();
    expect(
      screen.getByText(
        "(a git repository appeared here during the work: it was not removed. If it is not yours, delete it)",
        { exact: false },
      ),
    ).toBeTruthy();
  });
});
