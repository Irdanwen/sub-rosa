import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { destinationUrl, parseDestination } from "../lib/destinations";
import { answeredOnPhoneText, phoneMarkEvent, phoneTurnOffer } from "../lib/code/phone-approval";
import {
  changedFiles,
  digestSteps,
  intentParts,
  isStopUtterance,
  sandboxState,
  supervisedRuns,
  turnState,
  type PhoneTurn,
  type RunMirror,
} from "../lib/code/supervision";
import { steeringPartLabel } from "../lib/hermes-session-steer";
// Read through Vite (?raw), never node:fs: the test tsconfig has no @types/node.
import phoneSource from "../../src-tauri/src/code/phone/mod.rs?raw";

// The phone's supervision screens (lot C6.3): what they show, what they
// sign, and what they never offer.

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Map<string, Set<(event: { payload: unknown }) => void>>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (event: string, handler: (event: { payload: unknown }) => void) => {
    const set = mocks.listeners.get(event) ?? new Set();
    set.add(handler);
    mocks.listeners.set(event, set);
    return () => set.delete(handler);
  }),
}));

import { CodeKeysScreen } from "../components/mobile/screens/code/CodeKeysScreen";
import { CodeRoute } from "../components/mobile/screens/code/CodeRoute";
import { CodeRunScreen } from "../components/mobile/screens/code/CodeRunScreen";
import { CodeRunsScreen } from "../components/mobile/screens/code/CodeRunsScreen";
import {
  CodeApprovalKeysCard,
  groupsMatch,
  maskedFingerprint,
  pickGroups,
} from "../components/settings/CodeApprovalKeysCard";

const RUN = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f70";

function mirror(over: Partial<RunMirror> = {}): RunMirror {
  return {
    id: "0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f70",
    runId: RUN,
    deviceId: "mac",
    here: false,
    title: "Fix the parser",
    project: "acme",
    engine: "hermes",
    mode: "build",
    model: "kimi-k2-7-code",
    budgetUsd: 2,
    spentUsd: 0.38,
    status: "running",
    phase: "waiting",
    stepCount: 7,
    steps: [
      { n: 6, by: "tool", tool: "patch", files: 1, names: ["src/a.rs"], cost: 0.01, at: null },
      {
        n: 7,
        by: "tool",
        tool: "write_file",
        files: 4,
        names: ["src/b.rs", "src/c.rs"],
        cost: null,
        at: null,
      },
    ],
    createdAt: "2026-11-17T10:00:00Z",
    updatedAt: "2026-11-17T10:05:00Z",
    endedAt: null,
    ...over,
  };
}

function request(over: Record<string, unknown> = {}) {
  return {
    id: "6f1d2c3b-4a59-4e6f-8a7b-9c0d1e2f3a4b",
    runId: RUN,
    deviceId: "mac",
    callId: "call_7",
    tool: "terminal",
    summary: "git push origin code/passthrough",
    rule: "0123456789abcdef",
    expiresAt: "2099-01-01T00:00:00Z",
    status: "open",
    outcome: null,
    createdAt: "2026-11-17T10:05:00Z",
    updatedAt: "2026-11-17T10:05:00Z",
    answeredHere: false,
    ...over,
  };
}

let mirrors: RunMirror[] = [];
let requests: ReturnType<typeof request>[] = [];
let keys: unknown[] = [];

beforeEach(() => {
  vi.clearAllMocks();
  mocks.listeners.clear();
  mirrors = [mirror()];
  requests = [];
  keys = [];
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "code_run_mirrors_list") return mirrors;
    if (command === "code_approval_requests_list") return requests;
    if (command === "code_approval_keys_list") return keys;
    if (command === "code_phone_turns_list") return [];
    return "ok";
  });
});

describe("the run's screen", () => {
  it("offers Face ID for an approval, and signs exactly that request", async () => {
    requests = [request()];
    const user = userEvent.setup();
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} biometric />);
    expect(await screen.findByText("git push origin code/passthrough")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Approve with Face ID" }));
    expect(mocks.invoke).toHaveBeenCalledWith("code_approval_decide", {
      requestId: "6f1d2c3b-4a59-4e6f-8a7b-9c0d1e2f3a4b",
      choice: "once",
    });
  });

  it("says a desk-only call is decided on the Mac, with no button to decide it", async () => {
    requests = [request({ status: "desk_only", summary: "" })];
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} biometric />);
    const card = await screen.findByRole("region", { name: "Approval" });
    expect(within(card).getByText("Decide this one on your Mac.")).toBeInTheDocument();
    expect(within(card).queryAllByRole("button")).toEqual([]);
  });

  it("shows the intent and its files, and confirms or corrects it, signed", async () => {
    requests = [
      request({
        id: "7a1d2c3b-4a59-4e6f-8a7b-9c0d1e2f3a4b",
        tool: "intent",
        rule: "phone_intent",
        summary: "Fix the off-by-one in the tokenizer.\nsrc/parser.rs\nsrc/lexer.rs",
      }),
    ];
    const user = userEvent.setup();
    const speak = vi.fn(async () => null);
    render(
      <CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} speak={speak} biometric />,
    );
    const card = await screen.findByRole("region", { name: "Its intent" });
    expect(within(card).getByText("Fix the off-by-one in the tokenizer.")).toBeInTheDocument();
    expect(within(card).getByText("src/lexer.rs")).toBeInTheDocument();
    await user.click(within(card).getByRole("button", { name: "Read aloud" }));
    expect(speak).toHaveBeenCalledWith(
      "Fix the off-by-one in the tokenizer. Files: src/parser.rs, src/lexer.rs.",
    );
    await user.click(within(card).getByRole("button", { name: "Refuse and correct" }));
    expect(mocks.invoke).toHaveBeenCalledWith("code_approval_decide", {
      requestId: "7a1d2c3b-4a59-4e6f-8a7b-9c0d1e2f3a4b",
      choice: "deny",
    });
  });

  it("stops a working turn, and sends an instruction only between turns", async () => {
    mirrors = [mirror({ phase: "working" })];
    const user = userEvent.setup();
    const { unmount } = render(
      <CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} biometric />,
    );
    await user.click(await screen.findByRole("button", { name: "Stop the turn" }));
    expect(mocks.invoke).toHaveBeenCalledWith("code_phone_send", {
      runId: RUN,
      kind: "stop",
      text: "",
    });
    await user.type(screen.getByLabelText("Instruction"), "Run the tests");
    expect(screen.getByRole("button", { name: "Send with Face ID" })).toBeDisabled();
    unmount();
    mirrors = [mirror({ phase: "idle" })];
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} biometric />);
    await user.type(await screen.findByLabelText("Instruction"), "Run the tests");
    await user.click(screen.getByRole("button", { name: "Send with Face ID" }));
    expect(mocks.invoke).toHaveBeenCalledWith("code_phone_send", {
      runId: RUN,
      kind: "say",
      text: "Run the tests",
    });
  });

  it("says Face ID only where the key asks for it", async () => {
    requests = [request()];
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} />);
    expect(await screen.findByRole("button", { name: "Approve" })).toBeInTheDocument();
    expect(screen.queryByText(/Face ID/)).toBeNull();
  });

  it("marks the voice as an experiment and says what holds and what does not", async () => {
    mirrors = [mirror({ phase: "idle" })];
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} />);
    expect(await screen.findByText("Experimental")).toBeInTheDocument();
    expect(screen.getByText(/it often mishears file names/)).toBeInTheDocument();
    expect(screen.getByText(/Commands it already started keep running/)).toBeInTheDocument();
    expect(
      screen.getByText(/With no answer in 45 minutes, its turn is stopped/),
    ).toBeInTheDocument();
    expect(screen.queryByText(/Nothing changes until you confirm/)).toBeNull();
  });

  it("offers a stop while the run waits, and says what became of each turn", async () => {
    mirrors = [mirror({ phase: "waiting" })];
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "code_run_mirrors_list") return mirrors;
      if (command === "code_approval_requests_list") return [];
      if (command === "code_phone_turns_list")
        return [
          {
            id: "t2",
            runId: RUN,
            kind: "phone_say",
            text: "Run the tests",
            createdAt: "2026-11-17T10:06:00Z",
            outcome: "not_delivered:no_session",
          },
          {
            id: "t1",
            runId: RUN,
            kind: "phone_stop",
            text: "stop",
            createdAt: "2026-11-17T10:05:00Z",
            outcome: "not_stopped",
          },
        ];
      return "ok";
    });
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} />);
    expect(await screen.findByRole("button", { name: "Stop the turn" })).toBeInTheDocument();
    expect(
      await screen.findByText("Not given: the run is not open on your Mac."),
    ).toBeInTheDocument();
    expect(
      screen.getByText("Not stopped: your Mac could not reach the run. It stays held."),
    ).toBeInTheDocument();
  });

  it("reads again when a pass brings something, never on a clock", async () => {
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} biometric />);
    expect(await screen.findByText("Step 7")).toBeInTheDocument();
    requests = [request()];
    await act(async () => {
      for (const handler of mocks.listeners.get("subrosa://sync-updated") ?? [])
        handler({ payload: {} });
    });
    expect(await screen.findByText("git push origin code/passthrough")).toBeInTheDocument();
  });

  it("summarises the diff it may show, and says the diff stays on the Mac", async () => {
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} biometric />);
    expect(await screen.findByText("src/b.rs, src/c.rs and 2 more")).toBeInTheDocument();
    expect(
      screen.getByText(
        "The diff itself stays on your Mac: open the run there to review each change.",
      ),
    ).toBeInTheDocument();
  });
});

describe("the runs and the keys", () => {
  it("lists only other devices' runs, and points to the key when there is none", async () => {
    mirrors = [mirror(), mirror({ id: "x", runId: "run_ff", here: true, title: "Mine" })];
    render(<CodeRunsScreen onBack={() => {}} onOpenRun={() => {}} onOpenKeys={() => {}} />);
    expect(await screen.findByText("Fix the parser")).toBeInTheDocument();
    expect(screen.queryByText("Mine")).toBeNull();
    expect(await screen.findByText("Set up approvals on this phone")).toBeInTheDocument();
  });

  it("names the Code space as the desktop does, and offers no switch (lot X2)", async () => {
    mirrors = [mirror()];
    const { container } = render(
      <CodeRunsScreen onBack={() => {}} onOpenRun={() => {}} onOpenKeys={() => {}} />,
    );
    await screen.findByText("Fix the parser");
    // The screen keeps its name for assistive technology, and shows the
    // space's own icon and title (the component the sidebar draws).
    const heading = screen.getByRole("heading", { name: "Code runs" });
    const mark = heading.querySelector(".code-space-mark");
    // The icon stands beside the title's own words: "Code runs" stays readable.
    expect(mark?.textContent).toBe("Code runs");
    expect(mark?.querySelector("svg")).not.toBeNull();
    // The phone has no sidebar: no switch of spaces anywhere.
    expect(container.querySelector(".space-switch")).toBeNull();
    expect(screen.queryByRole("button", { name: "Chat" })).toBeNull();
  });

  it("shows this phone's fingerprint large, to compare with the Mac", async () => {
    keys = [
      {
        id: "k1",
        deviceId: "phone",
        deviceName: "iPhone",
        declaredProtection: "secure_enclave_biometry",
        fingerprint: "0A1B-2C3D-4E5F-6071-8293-A4B5-C6D7-E8F9",
        createdAt: "2026-11-17T10:00:00Z",
        revokedAt: null,
        here: true,
        acceptedHere: false,
      },
    ];
    const user = userEvent.setup();
    render(<CodeKeysScreen onBack={() => {}} />);
    expect(await screen.findByText("0A1B 2C3D 4E5F 6071")).toBeInTheDocument();
    expect(screen.getByText("8293 A4B5 C6D7 E8F9")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Revoke this key" }));
    await user.click(screen.getByRole("button", { name: "Revoke" }));
    expect(mocks.invoke).toHaveBeenCalledWith("code_approval_key_revoke", { keyId: "k1" });
  });

  it("gives the keyboard to the revoke confirmation, and gives it back (L132)", async () => {
    keys = [
      {
        id: "k1",
        deviceId: "phone",
        deviceName: "iPhone",
        declaredProtection: "secure_enclave_biometry",
        fingerprint: "0A1B-2C3D-4E5F-6071-8293-A4B5-C6D7-E8F9",
        createdAt: "2026-11-17T10:00:00Z",
        revokedAt: null,
        here: true,
        acceptedHere: false,
      },
    ];
    const user = userEvent.setup();
    mocks.invoke.mockClear();
    render(<CodeKeysScreen onBack={() => {}} />);
    const ask = await screen.findByRole("button", { name: "Revoke this key" });
    await user.click(ask);
    // Focus moves to the safe answer, never to the destructive one.
    const keep = screen.getByRole("button", { name: "Keep it" });
    const revoke = screen.getByRole("button", { name: "Revoke" });
    expect(keep).toHaveFocus();
    // Tab stays inside the confirmation, both ways.
    await user.tab();
    expect(revoke).toHaveFocus();
    await user.tab();
    expect(keep).toHaveFocus();
    await user.tab({ shift: true });
    expect(revoke).toHaveFocus();
    // Escape keeps the key, and focus goes back to the button that asked.
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("button", { name: "Keep it" })).toBeNull();
    expect(ask).toHaveFocus();
    expect(mocks.invoke).not.toHaveBeenCalledWith("code_approval_key_revoke", expect.anything());
  });
});

describe("the desk's acceptance (suivi L2 of C6.2, security review of C6.3)", () => {
  const FP = "0A1B-2C3D-4E5F-6071-8293-A4B5-C6D7-E8F9";

  it("asks for four distinct groups, drawn by the secure random source", () => {
    const secure = vi.spyOn(crypto, "getRandomValues");
    const groups = pickGroups();
    expect(secure).toHaveBeenCalled();
    expect(groups).toHaveLength(4);
    expect(new Set(groups).size).toBe(4);
    expect(groups.every((g) => g >= 1 && g <= 8)).toBe(true);
    secure.mockRestore();
  });

  it("matches only when every group asked for is typed as the key has it", () => {
    const all = { 2: "2c3d", 5: "8293", 6: "A4B5", 8: "E8F9" };
    expect(groupsMatch(FP, [2, 5, 6, 8], all)).toBe(true);
    // One group right is not enough, nor three.
    expect(groupsMatch(FP, [2, 5, 6, 8], { 2: "2C3D" })).toBe(false);
    expect(groupsMatch(FP, [2, 5, 6, 8], { ...all, 8: "E8F8" })).toBe(false);
    // Fewer than four groups asked for never matches.
    expect(groupsMatch(FP, [2], { 2: "2C3D" })).toBe(false);
  });

  it("hides the groups to type, and accepts only once all four are typed as the phone shows them", async () => {
    keys = [
      {
        id: "k1",
        deviceId: "phone",
        deviceName: "Phone",
        declaredProtection: "secure_enclave_biometry",
        fingerprint: FP,
        createdAt: "2026-11-17T10:00:00Z",
        revokedAt: null,
        here: false,
        acceptedHere: false,
      },
    ];
    // The secure source ranks groups 1, 3, 5 and 7 first.
    const secure = vi.spyOn(crypto, "getRandomValues").mockImplementation((array) => {
      (array as Uint32Array).set([0, 9, 1, 9, 2, 9, 3, 9]);
      return array;
    });
    const user = userEvent.setup();
    const { container } = render(<CodeApprovalKeysCard />);
    const accept = await screen.findByRole("button", { name: "Accept this key" });
    // Pass 2 of C6.3, M4: the groups to type are nowhere in the card; the
    // others are.
    const card = container.textContent ?? "";
    for (const hidden of ["0A1B", "4E5F", "8293", "C6D7"]) {
      expect(card).not.toContain(hidden);
      expect(container.innerHTML).not.toContain(hidden);
    }
    for (const shown of ["2C3D", "6071", "A4B5", "E8F9"]) expect(card).toContain(shown);
    expect(accept).toBeDisabled();
    await user.type(screen.getByLabelText("Group 1 as your phone shows it"), "0A1B");
    expect(accept).toBeDisabled();
    await user.type(screen.getByLabelText("Group 3 as your phone shows it"), "4E5F");
    await user.type(screen.getByLabelText("Group 5 as your phone shows it"), "8293");
    expect(accept).toBeDisabled();
    await user.type(screen.getByLabelText("Group 7 as your phone shows it"), "C6D7");
    expect(accept).toBeEnabled();
    await user.click(accept);
    expect(mocks.invoke).toHaveBeenCalledWith("code_approval_key_accept", {
      keyId: "k1",
      fingerprint: FP,
    });
    secure.mockRestore();
  });

  it("blanks exactly the groups asked", () => {
    expect(maskedFingerprint(FP, [2, 8])).toBe("0A1B-····-4E5F-6071-8293-A4B5-C6D7-····");
  });
});

describe("the pure parts", () => {
  it("takes a dictated stop for a stop, and nothing longer", () => {
    for (const said of [
      "Stop",
      "stop.",
      "Stop, s'il te plaît",
      "Arrête !",
      "Para ahora",
      "bitte stopp",
    ])
      expect(isStopUtterance(said), said).toBe(true);
    for (const said of [
      "Stop the build and remove the cache",
      "Ne t'arrête pas avant d'avoir fini",
      "",
      "please",
      "stop stop stop stop stop stop stop",
      // Seven words, most of them courtesy: too long to be taken for a stop.
      "ok hey stop please now bitte jetzt",
    ])
      expect(isStopUtterance(said), said).toBe(false);
  });

  it("reads an intent, the digest and the runs as the phone shows them", () => {
    expect(intentParts("Do it.\na.rs\nb.rs")).toEqual({
      sentence: "Do it.",
      files: ["a.rs", "b.rs"],
    });
    const steps = digestSteps(mirror().steps);
    expect(steps.map((s) => s.n)).toEqual([7, 6]);
    expect(changedFiles(steps)).toEqual(["src/b.rs", "src/c.rs", "src/a.rs"]);
    expect(digestSteps([{ n: "x" }, null, 3])).toEqual([]);
    const ended = mirror({
      id: "e",
      runId: "run_e",
      status: "completed",
      updatedAt: "2026-11-18T00:00:00Z",
    });
    expect(supervisedRuns([ended, mirror()]).map((m) => m.runId)).toEqual([RUN, "run_e"]);
  });

  it("opens a run from its notification, and nothing that is not a run id", () => {
    expect(parseDestination(`subrosa://code/${RUN}`)).toEqual({ kind: "code", runId: RUN });
    expect(destinationUrl({ kind: "code", runId: RUN })).toBe(`subrosa://code/${RUN}`);
    for (const bad of ["subrosa://code/..%2Fetc", "subrosa://code/run_XYZ", "subrosa://code/"])
      expect(parseDestination(bad), bad).toBeNull();
  });

  it("marks on the desk what came from the phone", () => {
    const event = phoneMarkEvent("sess", answeredOnPhoneText("once"));
    expect(event.payload).toEqual({ text: "Approved on your phone.", label: "From your phone" });
    expect(steeringPartLabel(event.payload)).toEqual({ label: "From your phone" });
    expect(steeringPartLabel({ text: "a steer" })).toEqual({});
    expect(answeredOnPhoneText("deny")).toBe("Refused on your phone.");
    expect(
      phoneTurnOffer({ turnId: "t", runId: RUN, sessions: ["s"], text: "x", shown: "y" }),
    ).toEqual({
      turnId: "t",
      runId: RUN,
      sessions: ["s"],
      text: "x",
      shown: "y",
    });
    expect(
      phoneTurnOffer({ turnId: "t", runId: RUN, sessions: [1], text: "x", shown: "y" }),
    ).toBeNull();
  });
});

// Pass 3 of C6.3 (M3): the proof by behaviour, next to the guard by
// patterns. Each screen that reads, under a simulated clock: it reads on
// mount, not once more in thirty minutes without a synchronisation event,
// then exactly once more per read when one arrives.
describe("the screens read on mount and on the sync event, never on a clock", () => {
  const READS = [
    "code_run_mirrors_list",
    "code_approval_requests_list",
    "code_approval_keys_list",
    "code_phone_turns_list",
  ];
  const counts = () => {
    const out: Record<string, number> = {};
    for (const [command] of mocks.invoke.mock.calls) {
      if (READS.includes(command as string))
        out[command as string] = (out[command as string] ?? 0) + 1;
    }
    return out;
  };
  const drain = async () => {
    for (let i = 0; i < 10; i++) await vi.advanceTimersByTimeAsync(0);
  };
  const route = (view: "code-runs" | "code-run" | "code-keys") =>
    view === "code-run" ? { view, runId: RUN } : { view };

  it.each([
    [
      "the runs",
      () => <CodeRunsScreen onBack={() => {}} onOpenRun={() => {}} onOpenKeys={() => {}} />,
    ],
    ["a run", () => <CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} />],
    ["the keys", () => <CodeKeysScreen onBack={() => {}} />],
    [
      "the route to the runs",
      () => <CodeRoute route={route("code-runs")} onBack={() => {}} onOpen={() => {}} />,
    ],
    [
      "the route to a run",
      () => <CodeRoute route={route("code-run")} onBack={() => {}} onOpen={() => {}} />,
    ],
    [
      "the route to the keys",
      () => <CodeRoute route={route("code-keys")} onBack={() => {}} onOpen={() => {}} />,
    ],
    ["the Mac's key card", () => <CodeApprovalKeysCard />],
  ])("%s", async (_label, element) => {
    vi.useFakeTimers();
    try {
      keys = [
        {
          id: "k1",
          deviceId: "phone",
          deviceName: "Phone",
          declaredProtection: "secure_enclave_biometry",
          fingerprint: "0A1B-2C3D-4E5F-6071-8293-A4B5-C6D7-E8F9",
          createdAt: "2026-11-17T10:00:00Z",
          revokedAt: null,
          here: false,
          acceptedHere: false,
        },
      ];
      render(element());
      await drain();
      const mounted = counts();
      expect(Object.keys(mounted).length).toBeGreaterThan(0);
      for (const n of Object.values(mounted)) expect(n).toBe(1);
      await vi.advanceTimersByTimeAsync(30 * 60 * 1000);
      await drain();
      expect(counts()).toEqual(mounted);
      await act(async () => {
        for (const handler of mocks.listeners.get("subrosa://sync-updated") ?? [])
          handler({ payload: {} });
      });
      await drain();
      const after = counts();
      for (const [command, n] of Object.entries(mounted))
        expect([command, after[command]]).toEqual([command, n + 1]);
    } finally {
      vi.useRealTimers();
    }
  });
});

// Lot C6.4: what the phone says of a run's sandbox, on the run's screen
// and on each approval card, read from the run's mirror by its id, under
// the simulated clock (no read without the sync event).
describe("the sandbox of the run's machine", () => {
  const BANNER = "Without a sandbox: the agent has the service's rights on this machine.";
  const UNKNOWN = "Its device did not say whether the agent works in a sandbox.";
  const reads = () =>
    mocks.invoke.mock.calls.filter(([command]) =>
      ["code_run_mirrors_list", "code_approval_requests_list", "code_phone_turns_list"].includes(
        command as string,
      ),
    ).length;
  const drain = async () => {
    for (let i = 0; i < 10; i++) await vi.advanceTimersByTimeAsync(0);
  };

  it.each([
    ["false", { sandboxed: false }, { banner: true, unknown: false }],
    ["true", { sandboxed: true }, { banner: false, unknown: false }],
    ["null", { sandboxed: null }, { banner: false, unknown: true }],
    ["absent", {}, { banner: false, unknown: true }],
  ] as const)("a run whose mark is %s", async (_label, over, expected) => {
    vi.useFakeTimers();
    try {
      const run = mirror(over as Partial<RunMirror>);
      if (!("sandboxed" in over)) delete (run as { sandboxed?: unknown }).sandboxed;
      // Another run of the account, without a sandbox: never this card's.
      mirrors = [
        run,
        mirror({
          id: "0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f71",
          runId: "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f71",
          sandboxed: false,
        }),
      ];
      requests = [request()];
      render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} />);
      await drain();
      const status = screen.getByRole("region", { name: "Where it stands" });
      const card = screen.getByRole("region", { name: "Approval" });
      for (const surface of [status, card]) {
        expect(within(surface).queryByText(BANNER) !== null).toBe(expected.banner);
        expect(within(surface).queryByText(UNKNOWN) !== null).toBe(expected.unknown);
        // Nothing on either surface says anything else of a sandbox (never
        // that the run is in one).
        const said = within(surface).queryAllByText(/sandbox/i);
        expect(said.length).toBe(Number(expected.banner) + Number(expected.unknown));
      }
      const mounted = reads();
      await vi.advanceTimersByTimeAsync(30 * 60 * 1000);
      await drain();
      expect(reads()).toBe(mounted);
    } finally {
      vi.useRealTimers();
    }
  });

  it("reads absent and null as unknown, and only false as without", () => {
    expect(sandboxState(undefined)).toBe("unknown");
    expect(sandboxState({})).toBe("unknown");
    expect(sandboxState({ sandboxed: null })).toBe("unknown");
    expect(sandboxState({ sandboxed: true })).toBe("reported");
    expect(sandboxState({ sandboxed: false })).toBe("none");
  });

  it("says why the desk refused a turn, and what to do, for every word the desk can write (L114)", () => {
    // The closed list is the desk's (`code::phone::OUTCOMES`): read from
    // its source, so a word added there without its sentence here fails.
    const list = /pub const OUTCOMES: &\[&str\] = &\[([\s\S]*?)\];/.exec(phoneSource)?.[1] ?? "";
    const words = [...list.matchAll(/^\s*"([a-z_:]+)",/gm)].map((m) => m[1] as string);
    expect(words).toContain("not_accepted:key");
    const turn = (outcome: string | null): PhoneTurn => ({
      id: "t",
      runId: RUN,
      kind: "phone_say",
      text: "Run the tests",
      createdAt: "2026-11-17T10:06:00Z",
      outcome,
    });
    const pending = turnState(turn(null));
    expect(pending).toBe("Waiting for your Mac.");
    const sentences = new Set<string>();
    for (const word of words) {
      const sentence = turnState(turn(word));
      expect(sentence, word).not.toBe(pending);
      sentences.add(sentence);
    }
    expect(sentences.size).toBe(words.length);
    expect(turnState(turn("not_accepted:key"))).toContain("accept it in Settings");
    expect(turnState(turn("not_accepted:clock"))).toContain("clock");
    // A word nobody wrote is no answer.
    expect(turnState(turn("something_else"))).toBe(pending);
  });
});
