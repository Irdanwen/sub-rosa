// @ts-expect-error node:fs is available in the Vitest runtime.
import { readFileSync } from "node:fs";
// A trusted folder's commands and references (lot C3.3): offered only once
// Rust lists them for a trusted folder, matched by exact name without ever
// taking a command the composer handles itself, prepared by Rust, and asked
// about (a form for missing fields, a confirmation for files out of the
// folder) before anything is sent.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

import { composerMentionItems } from "../lib/agent-mentions";
import {
  clearProjectFiles,
  currentProjectCommandRequest,
  inlineParams,
  loadProjectFiles,
  matchProjectCommands,
  needsForm,
  type ProjectCommand,
  type ProjectCommandRequest,
  paramProblem,
  parseProjectCommand,
  profileOfGoal,
  projectCommandSubmission,
  projectFilesSnapshot,
  referenceMentionItems,
  releaseDraftProjectFiles,
  subscribeProjectFiles,
} from "../lib/code/project-commands";
import { classifyHermesEvent } from "../lib/hermes-control-plane";

const FOLDER = "/Users/me/project";
const SESSION = "chat-1";

function command(name: string, extra: Partial<ProjectCommand> = {}): ProjectCommand {
  return {
    name,
    description: `Does ${name}`,
    source: `.claude/commands/${name}.md`,
    params: [],
    subtask: false,
    runs: [],
    ...extra,
  };
}

const REVIEW = command("review", { runs: ["git diff"] });
const DEPLOY = command("deploy", {
  params: [
    { key: "target", inputType: "select", required: true, options: ["staging", "prod"] },
    { key: "count", inputType: "number", required: false, default: "1" },
  ],
});
const SHADOW = command("model");

type Expand = { request: Record<string, unknown> };
let expansions: Expand["request"][] = [];
let expandAnswers: unknown[] = [];

beforeEach(async () => {
  expansions = [];
  expandAnswers = [];
  mocks.invoke.mockReset();
  mocks.invoke.mockImplementation(async (name: string, args: Expand) => {
    if (name === "code_project_commands") {
      return { trusted: true, commands: [REVIEW, DEPLOY, SHADOW, command("git:log")] };
    }
    if (name === "code_references_list") {
      return {
        trusted: true,
        references: [
          { alias: "docs", kind: "repository", root: "/cache/docs", source: "x", ready: true },
          { alias: "later", kind: "repository", root: null, source: "y", ready: false },
        ],
      };
    }
    if (name === "code_project_command_expand") {
      expansions.push(args.request);
      const next = expandAnswers.shift();
      if (next instanceof Error) throw next;
      return next ?? { status: "ready", prompt: "PREPARED", subtask: false, pending: 0 };
    }
    throw new Error(`unexpected ${name}`);
  });
  await loadProjectFiles(FOLDER, SESSION, true);
});

afterEach(() => clearProjectFiles());

/** Answers the next request the composer makes of the person. */
function answerNext(answer: (request: ProjectCommandRequest) => void) {
  return new Promise<void>((done) => {
    const timer = setInterval(() => {
      const pending = currentProjectCommandRequest();
      if (pending) {
        clearInterval(timer);
        answer(pending);
        done();
      }
    }, 1);
  });
}

describe("project commands", () => {
  it("lists nothing for a folder that is not trusted", async () => {
    await loadProjectFiles(FOLDER, SESSION, false);
    expect(projectFilesSnapshot().commands).toEqual([]);
    // The trusted load before: the commands, the references, and the copy
    // of the repository not ready yet. Nothing for the untrusted one.
    expect(mocks.invoke).toHaveBeenCalledTimes(3);
    expect(mocks.invoke).toHaveBeenCalledWith("code_references_sync", {
      request: { folder: FOLDER, sessionId: SESSION },
    });
    expect(await projectCommandSubmission("/review")).toBeNull();
  });

  it("offers a trusted folder's commands in a chat not started yet (L18)", async () => {
    clearProjectFiles();
    mocks.invoke.mockClear();
    await loadProjectFiles(FOLDER, "", true);
    expect(matchProjectCommands("re").map((item) => item.name)).toEqual(["review"]);
    expect(projectFilesSnapshot()).toMatchObject({ folder: FOLDER, sessionId: "" });
    // The first message prepares the command with no session yet.
    const prepared = await projectCommandSubmission("/review src");
    expect(prepared?.runtimeContent).toBe("PREPARED");
    expect(expansions[0]).toMatchObject({ folder: FOLDER, sessionId: "", name: "review" });
    // A folder not trusted offers nothing, with or without a session.
    await loadProjectFiles(FOLDER, "", false);
    expect(matchProjectCommands("")).toEqual([]);
    expect(await projectCommandSubmission("/review")).toBeNull();
    // No folder, nothing.
    await loadProjectFiles("", "", true);
    expect(matchProjectCommands("")).toEqual([]);
  });

  it("lets a chat's own load stand when the draft is released (L18)", async () => {
    await loadProjectFiles(FOLDER, "", true);
    releaseDraftProjectFiles();
    expect(projectFilesSnapshot().commands).toEqual([]);
    await loadProjectFiles(FOLDER, "", true);
    await loadProjectFiles(FOLDER, SESSION, true);
    releaseDraftProjectFiles();
    expect(projectFilesSnapshot()).toMatchObject({ sessionId: SESSION });
    expect(matchProjectCommands("re").length).toBe(1);
  });

  it("matches only an exact name of the folder, never a built-in command", () => {
    expect(parseProjectCommand("/review src/x")).toMatchObject({
      command: { name: "review" },
      argument: "src/x",
    });
    expect(parseProjectCommand("/git:log")?.command.name).toBe("git:log");
    expect(parseProjectCommand("/revie")).toBeNull();
    expect(parseProjectCommand("/Review")).toBeNull();
    expect(parseProjectCommand("/model gpt")).toBeNull();
    expect(parseProjectCommand("review")).toBeNull();
    expect(matchProjectCommands("").map((item) => item.name)).not.toContain("model");
    expect(matchProjectCommands("re").map((item) => item.name)).toEqual(["review"]);
  });

  it("takes declared fields out of the arguments", () => {
    expect(inlineParams('target=prod count="3" rest of it other=1', DEPLOY.params)).toEqual({
      rest: "rest of it other=1",
      values: { target: "prod", count: "3" },
    });
    expect(paramProblem(DEPLOY.params[0], "nowhere")).toBeTruthy();
    expect(paramProblem(DEPLOY.params[1], "x")).toBeTruthy();
    expect(paramProblem(DEPLOY.params[1], "")).toBeNull();
    expect(needsForm(DEPLOY.params, { target: "", count: "1" })).toBe(true);
    expect(needsForm(DEPLOY.params, { target: "prod", count: "1" })).toBe(false);
  });

  it("sends Rust's prompt and shows what the person typed", async () => {
    const prepared = await projectCommandSubmission("/review src", (text) => `${text}+docs`);
    expect(prepared).toEqual({
      displayContent: "/review src+docs",
      runtimeContent: "PREPARED+docs",
      titleContent: "/review src",
      typedMessage: "/review src",
    });
    expect(expansions[0]).toMatchObject({
      folder: FOLDER,
      sessionId: SESSION,
      name: "review",
      arguments: "src",
      approvedPaths: [],
    });
  });

  it("hands a command with an agent to a delegated profile", async () => {
    expandAnswers = [
      {
        status: "ready",
        prompt:
          "Hand this request to a delegated agent with delegate_task, its goal starting with `[profile: explore]`.\n\nLOOK",
        agent: "explore",
        subtask: true,
        pending: 0,
      },
    ];
    const prepared = await projectCommandSubmission("/review");
    // The app's prompt, sent whole and once.
    expect(prepared?.runtimeContent?.match(/\[profile: explore\]/g)).toHaveLength(1);
    expect(prepared?.runtimeContent).toContain("LOOK");
  });

  it("asks before including files out of the folder, and sends exactly those", async () => {
    expandAnswers = [{ status: "ask", paths: ["/etc/hosts", "/p/.env"], secret: ["/p/.env"] }];
    const asked = answerNext((request) => {
      expect(request.kind).toBe("ask");
      if (request.kind === "ask") {
        expect(request.paths).toEqual(["/etc/hosts", "/p/.env"]);
        // The environment file is said to go to the model.
        expect(request.secret).toEqual(["/p/.env"]);
        request.resolve(true);
      }
    });
    const pending = projectCommandSubmission("/review");
    await asked;
    await expect(pending).resolves.toMatchObject({ runtimeContent: "PREPARED" });
    expect(expansions[1].approvedPaths).toEqual(["/etc/hosts", "/p/.env"]);
  });

  it("sends nothing when the person refuses the files", async () => {
    expandAnswers = [{ status: "ask", paths: ["/etc/hosts"] }];
    const asked = answerNext((request) => {
      if (request.kind === "ask") request.resolve(false);
    });
    const pending = projectCommandSubmission("/review");
    await asked;
    await expect(pending).rejects.toThrow(/files you did not allow/);
    expect(expansions).toHaveLength(1);
  });

  it("opens the form for a missing required field, then sends its values", async () => {
    const asked = answerNext((request) => {
      expect(request.kind).toBe("form");
      if (request.kind === "form") {
        expect(request.values).toEqual({ target: "", count: "1" });
        request.resolve({ target: "staging", count: "2" });
      }
    });
    const pending = projectCommandSubmission("/deploy now");
    await asked;
    await pending;
    expect(expansions[0]).toMatchObject({
      arguments: "now",
      params: { target: "staging", count: "2" },
    });
  });

  it("does not open the form when every field is given inline", async () => {
    await projectCommandSubmission("/deploy target=prod");
    expect(expansions[0].params).toEqual({ target: "prod", count: "1" });
  });

  it("keeps Rust's refusal as the person's sentence", async () => {
    expandAnswers = [Object.assign(new Error("This folder has no such command."))];
    await expect(projectCommandSubmission("/review")).rejects.toThrow(
      "This folder has no such command.",
    );
  });

  it("refuses a command whose file Sub Rosa cannot read", async () => {
    mocks.invoke.mockImplementation(async (name: string) => {
      if (name === "code_project_commands") {
        return { trusted: true, commands: [command("broken", { broken: "not readable" })] };
      }
      return { trusted: true, references: [] };
    });
    await loadProjectFiles(FOLDER, SESSION, true);
    await expect(projectCommandSubmission("/broken")).rejects.toThrow(/cannot read/);
  });

  it("tells the menu when the commands change", async () => {
    const seen = vi.fn();
    const stop = subscribeProjectFiles(seen);
    clearProjectFiles();
    stop();
    expect(seen).toHaveBeenCalled();
  });
});

describe("references", () => {
  it("offers a ready reference as a folder, and a path under it as a file", async () => {
    expect(referenceMentionItems("do")).toEqual([
      expect.objectContaining({ kind: "folder", label: "docs/", path: "/cache/docs" }),
    ]);
    expect(referenceMentionItems("docs/guide.md")).toEqual([
      expect.objectContaining({ kind: "file", path: "/cache/docs/guide.md" }),
    ]);
    expect(referenceMentionItems("docs/../x")).toEqual([]);
    expect(referenceMentionItems("later")).toEqual([]);
    const items = await composerMentionItems({
      query: "docs/a",
      listEntries: async () => [],
      listNotes: async () => [],
    });
    expect(items[0]).toMatchObject({ path: "/cache/docs/a" });
  });
});

describe("delegated agents", () => {
  it("reads a profile at the start of a goal", () => {
    expect(profileOfGoal("[profile: explore] find the bug")).toEqual({
      profile: "explore",
      goal: "find the bug",
    });
    expect(profileOfGoal("find the bug")).toEqual({ goal: "find the bug" });
  });

  it("reads a mark as the plugin does, from the one grammar", () => {
    // Second pass (B2): a goal that starts like a mark and does not read as
    // one is `explore`, the strictest, as the plugin holds the child.
    for (const goal of [
      "[profile: code reviewer] x",
      "[Profile: explore] x",
      "[profile: a/b] x",
      "[profile: explore!] x",
    ]) {
      expect(profileOfGoal(goal).profile).toBe("explore");
    }
    expect(profileOfGoal("[profile: re.viewer] x").profile).toBe("re.viewer");
    const plugin = readFileSync("src-tauri/src/hermes/subrosa_code.py", "utf8") as string;
    // The plugin writes no grammar of its own: it reads the shared file.
    expect(plugin).toContain("profile_mark.json");
    expect(plugin).not.toMatch(/re\.compile\(r"\^\\s\*\\\[profile/);
  });

  it("keeps what a subagent spent from its completion", () => {
    const event = classifyHermesEvent({
      type: "subagent.complete",
      session_id: "s",
      payload: { subagent_id: "a1", input_tokens: 1200, output_tokens: 300, model: "m" },
    } as never);
    expect(event.kind).toBe("background_activity");
    if (event.kind === "background_activity") {
      expect(event.activity.usage).toEqual({ inputTokens: 1200, outputTokens: 300, model: "m" });
    }
    const none = classifyHermesEvent({
      type: "subagent.progress",
      session_id: "s",
      payload: { subagent_id: "a1" },
    } as never);
    if (none.kind === "background_activity") expect(none.activity.usage).toBeUndefined();
  });
});
