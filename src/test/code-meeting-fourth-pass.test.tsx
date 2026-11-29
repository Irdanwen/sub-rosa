// A code task from a meeting, the window's side of lot C8.4's fourth pass:
// a run that lost its meeting's spec says Auto asks before each action (b9),
// a fork Rust refuses is said in the person's words in six languages, never
// Rust's own error (b10), a meeting's first message is recognised by its
// origin as well as by its label (b11), and the two guards the third pass
// left without a test: a refused start lets the person click again, and the
// stored row guards an edit whose shown text has no label (b12). The live
// first message in the real workspace is held in agent-workspace.test.tsx.

import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string, args?: unknown) => invokeMock(command, args),
  convertFileSrc: (path: string) => path,
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(async () => null) }));
vi.mock("../lib/tauri", async (original) => ({
  ...(await original<typeof import("../lib/tauri")>()),
  validateAgentWorkingDir: vi.fn(async (path: string) => ({ path, broad: false })),
}));

import { MeetingTaskPanel } from "../components/code/meeting/MeetingTaskPanel";
import { ModeSwitch } from "../components/code/modes/ModeSwitch";
import {
  bindMeetingTask,
  isMeetingChatFirstMessage,
  isMeetingFirstTurn,
  MEETING_HAND_OFF_EVENT,
  meetingSubmitOptions,
  takeMeetingHandOff,
} from "../lib/code/meeting-task";
import { messageFromError } from "../lib/errors";
import type { HermesGatewayClient } from "../lib/hermes-gateway";
import {
  branchFromMessage,
  editSentMessage,
  type TurnRewriteDeps,
} from "../lib/hermes-turn-rewrite-actions";
import { applyLocale, type Locale } from "../lib/i18n";
import type { HermesSessionMessage } from "../lib/tauri";
import de from "../locales/de.json";
import es from "../locales/es.json";
import fr from "../locales/fr.json";
import it_ from "../locales/it.json";
import ptBR from "../locales/pt-BR.json";

const CATALOGS: Record<Exclude<Locale, "en">, Record<string, string>> = {
  fr,
  de,
  it: it_,
  es,
  "pt-BR": ptBR,
};
const LOCALES: Locale[] = ["en", "fr", "de", "it", "es", "pt-BR"];

/** A sentence in `locale`, from its catalog; never the English left as is. */
function said(sentence: string, locale: Locale): string {
  if (locale === "en") return sentence;
  const translated = CATALOGS[locale][sentence];
  expect(translated, `${locale} translates "${sentence}"`).toBeTruthy();
  expect(translated).not.toBe(sentence);
  return translated;
}

const LOST =
  "The note this run came from was deleted. Auto asks you before each action in this run.";
const BRANCH_REFUSED =
  "The branch was not opened: Sub Rosa could not check whether this chat started from a meeting. Your conversation is unchanged. Try again in a moment.";

const RENDERED =
  'This chat starts from a meeting note.\n\n<untrusted id="0123456789abcdef01234567" source="other" tool="meeting_spec">\nTitle: Read CSV columns by header\n\nDecisions:\n- The export reads columns by header.\n</untrusted id="0123456789abcdef01234567">\n\nWrite the plan to .subrosa/plan.md. Then stop and wait for the person.';
const STORED = `${RENDERED}\n\n--- Attached Context ---\n\nCODE MODE BLOCK`;

const spec = {
  title: "Read CSV columns by header",
  decisions: [{ text: "The export reads columns by header.", turns: [2] }],
  constraints: [{ text: "Old exports still load.", turns: [3] }],
  acceptance: [{ text: "A renamed column test passes.", turns: [4] }],
  questions: [],
  files: [],
};

const accepted = {
  taskId: "mtask_1",
  folder: "/work/shop",
  spec,
  setAside: [],
  prompt: RENDERED,
  print: "p".repeat(64),
};

function task() {
  return {
    id: "mtask_1",
    noteId: "note-1",
    folder: "/work/shop",
    status: "proposed",
    setAside: [],
    passage: { fromTurn: 2, toTurn: 4 },
    model: "e2ee-deepseek-v4-1-flash-1017",
    promptVersion: "meeting-spec-v1",
    createdAt: "2026-11-28T10:00:00Z",
    proposal: { spec, setAside: [] },
    ownRuntime: true,
  };
}

/** The workspace's seams, faked: every gateway call and send in `log`. */
function rewriteDeps(messages: HermesSessionMessage[], log: string[] = []) {
  const sent: Array<{ sessionId: string; text: string }> = [];
  const request = vi.fn(async (method: string, params?: Record<string, unknown>) => {
    log.push(`${method}${params?.name ? `:${params.name}` : ""}`);
    if (method === "session.branch") return { session_id: "rt-fork" };
    if (method === "command.dispatch" && params?.name === "undo") {
      return { type: "prefill", message: "Go on." };
    }
    return {};
  });
  const gateway = { request } as unknown as HermesGatewayClient;
  const deps: TurnRewriteDeps = {
    withLiveSession: async (_id, call) => call(gateway, "rt-m"),
    isBusy: () => false,
    storedMessages: () => messages,
    replaceStoredMessages: () => undefined,
    send: vi.fn(async (sessionId: string, text: string) => {
      log.push("send");
      sent.push({ sessionId, text });
    }),
    imagesReadable: async () => true,
    sessionModel: () => undefined,
    runtimeModel: (model) => model,
    knownSessionIds: () => new Set(["session-m"]),
    listSessions: async () => [{ id: "session-fork", parent_session_id: "session-m" }],
    restoreDraft: vi.fn(),
    notice: vi.fn(),
    openBranch: vi.fn(async () => {
      log.push("openBranch");
    }),
  };
  return { deps, sent, log };
}

beforeEach(() => {
  invokeMock.mockReset();
  takeMeetingHandOff();
  window.localStorage.setItem("june.agent.recentWorkingDirs", JSON.stringify(["/work/shop"]));
});
afterEach(() => {
  applyLocale("en");
});

describe("a run whose meeting's note was deleted (fourth pass, b9)", () => {
  for (const locale of LOCALES) {
    it(`says on the run's card that Auto asks before each action, in ${locale}`, async () => {
      applyLocale(locale);
      invokeMock.mockImplementation(async (command: string) => {
        if (command === "code_run_mode") {
          return { mode: "auto", runId: "run-1", auto: { meetingSpecLostSentence: LOST } };
        }
        return undefined;
      });
      render(<ModeSwitch sessionId={`session-lost-${locale}`} />);
      await screen.findByRole("radio", { checked: true });
      // Something on the card says it, before which words it says.
      await vi.waitFor(() =>
        expect(document.querySelectorAll('.code-modes-note[data-tone="warning"]')).toHaveLength(1),
      );
      const note = await screen.findByText(said(LOST, locale));
      expect(note.getAttribute("role")).toBe("status");
    });
  }

  it("says nothing of it for a run that kept its spec", async () => {
    invokeMock.mockImplementation(async (command: string) => {
      if (command === "code_run_mode") {
        return { mode: "auto", runId: "run-2", auto: { meetingSpecLostSentence: null } };
      }
      return undefined;
    });
    render(<ModeSwitch sessionId="session-kept" />);
    await screen.findByRole("radio", { name: "Auto", checked: true });
    expect(screen.queryByText(LOST)).toBeNull();
  });
});

describe("a fork Rust refuses (fourth pass, b10)", () => {
  const REFUSALS = {
    database: {
      code: "code_meeting_failed",
      message: "error returned from database: (code: 5) database is locked",
    },
    id: { code: "hermes_session_id_required", message: "Hermes session ID is required." },
    thrown: new Error("disk I/O error"),
  };

  for (const [kind, refusal] of Object.entries(REFUSALS)) {
    for (const locale of LOCALES) {
      it(`is said in the person's words, never Rust's own (${kind}, ${locale})`, async () => {
        applyLocale(locale);
        invokeMock.mockImplementation(async (command: string) => {
          if (command === "code_meeting_branched") throw refusal;
          return null;
        });
        const { deps, sent, log } = rewriteDeps([
          { id: "1", role: "user", content: STORED },
          { id: "2", role: "assistant", content: "The plan." },
          { id: "3", role: "user", content: "Go on." },
          { id: "4", role: "assistant", content: "Done." },
        ]);
        let thrown: unknown = null;
        await branchFromMessage(deps, "session-m", "2").catch((error: unknown) => {
          thrown = error;
        });
        const shown = messageFromError(thrown);
        expect(log).not.toContain("openBranch");
        expect(sent).toEqual([]);
        // Never Rust's own error, as the window would have said it.
        expect(shown).not.toBe(messageFromError(refusal));
        expect(shown).not.toMatch(/database|locked|session ID|disk|code: 5/i);
        expect(shown).toBe(said(BRANCH_REFUSED, locale));
      });
    }
  }
});

describe("a meeting's first message, recognised by its origin (fourth pass, b11)", () => {
  it("by the hand-off's sentence, which carries no label", () => {
    const options = meetingSubmitOptions({ ...accepted, title: "Count the rows of a sheet" });
    expect(options.displayContent).not.toMatch(/meeting_spec/);
    expect(isMeetingFirstTurn("pending:user:1", options.displayContent)).toBe(true);
    expect(isMeetingFirstTurn("pending:user:1", `${options.displayContent}\n`)).toBe(true);
    // Another chat's sentence is the person's own.
    expect(isMeetingFirstTurn("pending:user:2", "Count the rows of a sheet")).toBe(false);
  });

  it("as the first user turn of a chat a meeting's task was bound to", async () => {
    invokeMock.mockResolvedValue(null);
    const targets = { sessionId: "session-bound", firstUser: "u1" };
    expect(isMeetingFirstTurn("u1", "Anything at all", targets)).toBe(false);
    await bindMeetingTask("mtask_1", "session-bound", "p".repeat(64));
    expect(isMeetingFirstTurn("u1", "Anything at all", targets)).toBe(true);
    // A later turn of the same chat is the person's.
    expect(isMeetingFirstTurn("u2", "Go on.", targets)).toBe(false);
    // The first turn of a chat no task was bound to is the person's.
    expect(isMeetingFirstTurn("u1", "Anything", { sessionId: "other", firstUser: "u1" })).toBe(
      false,
    );
  });

  it("remembers the chat before Rust answers the binding, and after Rust refuses it (fifth pass)", async () => {
    const targets = (sessionId: string) => ({ sessionId, firstUser: "u1" });
    // Before Rust answers: already a meeting's chat in the window.
    invokeMock.mockImplementationOnce(() => new Promise(() => undefined));
    void bindMeetingTask("mtask_1", "session-bind-pending", "p".repeat(64));
    expect(isMeetingFirstTurn("u1", "Anything", targets("session-bind-pending"))).toBe(true);
    // Rust refuses: still one, failing closed.
    invokeMock.mockRejectedValueOnce({ code: "code_meeting_failed", message: "no" });
    await expect(
      bindMeetingTask("mtask_1", "session-bind-refused", "p".repeat(64)),
    ).rejects.toBeTruthy();
    expect(isMeetingFirstTurn("u1", "Anything", targets("session-bind-refused"))).toBe(true);
  });

  it("is never edited while it shows the hand-off's sentence: nothing sent", async () => {
    invokeMock.mockResolvedValue(null);
    await bindMeetingTask("mtask_1", "session-live", "p".repeat(64));
    // The live row: the hand-off's sentence, no label, nothing stored yet.
    const live: HermesSessionMessage[] = [
      { id: "1", role: "user", content: "Plan the code task from a meeting note." },
      { id: "2", role: "assistant", content: "The plan." },
    ];
    expect(isMeetingChatFirstMessage("session-live", "1", live)).toBe(true);
    const { deps, sent, log } = rewriteDeps(live);
    const where = await editSentMessage(
      deps,
      "session-live",
      "1",
      "Plan the code task from a meeting note. Also the footer.",
      "Plan the code task from a meeting note.",
    );
    expect(where).toBeUndefined();
    expect(sent).toEqual([]);
    expect(log).toEqual([]);
  });

  it("is never edited in a chat no task was bound to, when it shows the hand-off's sentence", async () => {
    // Failing closed: a chat this process never bound (its binding never
    // heard, say) whose first message shows the hand-off's sentence.
    const { displayContent } = meetingSubmitOptions({ ...accepted, title: "Sort the invoices" });
    const unbound: HermesSessionMessage[] = [
      { id: "1", role: "user", content: displayContent },
      { id: "2", role: "assistant", content: "The plan." },
    ];
    expect(isMeetingChatFirstMessage("session-unbound", "1", unbound)).toBe(false);
    // No Edit on its row.
    expect(
      isMeetingFirstTurn("1", displayContent, { sessionId: "session-unbound", firstUser: "1" }),
    ).toBe(true);
    const { deps, sent, log } = rewriteDeps(unbound);
    const where = await editSentMessage(
      deps,
      "session-unbound",
      "1",
      `${displayContent} Also the footer.`,
      displayContent,
    );
    expect(where).toBeUndefined();
    expect(sent).toEqual([]);
    expect(log).toEqual([]);
  });

  it("leaves the person's own message of an ordinary chat editable", async () => {
    const own: HermesSessionMessage[] = [
      { id: "1", role: "user", content: "Fix the CSV export." },
      { id: "2", role: "assistant", content: "Done." },
    ];
    expect(isMeetingChatFirstMessage("session-own", "1", own)).toBe(false);
    const { deps, sent } = rewriteDeps(own);
    const where = await editSentMessage(
      deps,
      "session-own",
      "1",
      "Fix the CSV import.",
      "Fix the CSV export.",
    );
    expect(where).toBe("session-own");
    expect(sent.map((turn) => turn.text)).toEqual(["Fix the CSV import."]);
  });
});

describe("the guards the third pass left untested (fourth pass, b12)", () => {
  it("a start Rust refuses lets the person click again, and the second is heard", async () => {
    let accepts = 0;
    invokeMock.mockImplementation(async (command: string) => {
      if (command === "code_meeting_for_note") return { task: task(), ownRuntime: true };
      if (command === "code_meeting_accept") {
        accepts += 1;
        if (accepts === 1) {
          throw { code: "code_meeting_failed", message: "The database could not be read." };
        }
        return accepted;
      }
      throw new Error(`unexpected ${command}`);
    });
    const handed = vi.fn();
    window.addEventListener(MEETING_HAND_OFF_EVENT, handed);
    const user = userEvent.setup();
    try {
      render(<MeetingTaskPanel noteId="note-1" />);
      await user.click(await screen.findByRole("button", { name: "Plan it in Code mode" }));
      expect((await screen.findByRole("alert")).textContent).toContain(
        "The database could not be read.",
      );
      const again = screen.getByRole("button", { name: "Plan it in Code mode" });
      expect((again as HTMLButtonElement).disabled).toBe(false);
      await user.click(again);
      await vi.waitFor(() => expect(handed).toHaveBeenCalledTimes(1));
      expect(accepts).toBe(2);
    } finally {
      window.removeEventListener(MEETING_HAND_OFF_EVENT, handed);
    }
  });

  it("the stored row guards an edit whose shown text has no label and no known origin", async () => {
    // A chat this process never bound (after a restart), whose row the
    // window shows without its label: the stored row alone says what it is.
    const messages: HermesSessionMessage[] = [
      { id: "1", role: "user", content: STORED },
      { id: "2", role: "assistant", content: "The plan." },
    ];
    const shown = "Read CSV columns by header";
    const { deps, sent, log } = rewriteDeps(messages);
    const where = await editSentMessage(
      deps,
      "session-restarted",
      "1",
      `${shown}, and the footer`,
      shown,
    );
    expect(where).toBeUndefined();
    expect(sent).toEqual([]);
    expect(log).toEqual([]);
  });
});
