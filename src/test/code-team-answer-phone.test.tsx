import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The phone answers the pilot (lot C7.6, pass 2), on the real screens and
// the real bridge double: what it signs, what it never offers, and what it
// says of the desk's word.

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

import { CodeRunScreen } from "../components/mobile/screens/code/CodeRunScreen";
import { TeamPhone } from "../components/mobile/screens/code/TeamPhone";
import { labTeamDigest } from "../dev/code-lab-team";
import { parseTeamDigest } from "../lib/code/team-digest";
import { type PhoneTurn, turnState } from "../lib/code/supervision";

const RUN = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f70";

function mirror(team: unknown, here = false) {
  return {
    id: "0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f70",
    runId: RUN,
    deviceId: "mac",
    here,
    title: "Add the route",
    project: "acme",
    engine: "hermes",
    mode: "build",
    model: "kimi-k2-7-code",
    budgetUsd: 2,
    spentUsd: 0.38,
    status: "running",
    phase: "waiting",
    stepCount: 0,
    steps: [],
    createdAt: "2026-11-17T10:00:00Z",
    updatedAt: "2026-11-17T10:05:00Z",
    endedAt: null,
    team,
  };
}

let mirrors: ReturnType<typeof mirror>[] = [];
let turns: PhoneTurn[] = [];
let sendError: string | null = null;

beforeEach(() => {
  vi.clearAllMocks();
  sendError = null;
  turns = [];
  mirrors = [mirror(labTeamDigest("answer"))];
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "code_run_mirrors_list") return mirrors;
    if (command === "code_approval_requests_list") return [];
    if (command === "code_approval_keys_list") return [];
    if (command === "code_phone_turns_list") return turns;
    if (command === "code_phone_send" && sendError) throw new Error(sendError);
    return "ok";
  });
});
afterEach(cleanup);

function turn(over: Partial<PhoneTurn>): PhoneTurn {
  return {
    id: "t1",
    runId: RUN,
    kind: "phone_answer",
    text: "Use the messages route",
    createdAt: "2026-11-17T10:06:00Z",
    outcome: null,
    ...over,
  };
}

describe("the digest names the question", () => {
  it("carries the question's number, and refuses a digest without it", () => {
    const digest = labTeamDigest("answer");
    expect(parseTeamDigest(digest)?.ask).toEqual({ n: 3, q: 1, text: digest.ask?.text });
    const { q: _q, ...withoutQ } = digest.ask as { n: number; q: number; text: string };
    expect(parseTeamDigest({ ...digest, ask: withoutQ })).toBeNull();
    expect(parseTeamDigest({ ...digest, ask: { ...withoutQ, q: "1" } })).toBeNull();
  });
});

describe("on the team's panel", () => {
  it("offers no field without a gesture to sign it", () => {
    const { container } = render(<TeamPhone team={labTeamDigest("answer")} />);
    expect(screen.getByText("Answer on your computer.")).toBeInTheDocument();
    expect(container.querySelector("textarea, button")).toBeNull();
  });

  it("offers no field when the pilot asks nothing", () => {
    const { container } = render(
      <TeamPhone team={labTeamDigest("working")} onAnswer={async () => {}} />,
    );
    expect(container.querySelector("textarea")).toBeNull();
  });

  it("offers no field for a question the loop does not wait on the person for", () => {
    const { container } = render(
      <TeamPhone
        team={{ ...labTeamDigest("answer"), waiting: "decision" }}
        onAnswer={async () => {}}
      />,
    );
    expect(container.querySelector("textarea")).toBeNull();
    expect(screen.getByText("Answer on your computer.")).toBeInTheDocument();
  });

  it("hands the question's numbers and the text, trimmed, to the gesture", async () => {
    const sent: unknown[] = [];
    render(
      <TeamPhone
        team={labTeamDigest("answer")}
        onAnswer={async (ask, text) => {
          sent.push([ask, text]);
        }}
      />,
    );
    const send = screen.getByRole("button", { name: "Send answer" });
    expect(send).toBeDisabled();
    await userEvent.type(
      screen.getByLabelText("Your answer to the pilot"),
      "  Use the messages route ",
    );
    await userEvent.click(send);
    expect(sent).toEqual([[{ n: 3, q: 1 }, "Use the messages route"]]);
    await waitFor(() => expect(screen.getByLabelText("Your answer to the pilot")).toHaveValue(""));
  });

  it("sends once, however many times the form is submitted while it is busy", async () => {
    let release: () => void = () => {};
    const onAnswer = vi.fn(() => new Promise<void>((resolve) => (release = resolve)));
    render(<TeamPhone team={labTeamDigest("answer")} onAnswer={onAnswer} />);
    await userEvent.type(screen.getByLabelText("Your answer to the pilot"), "Use it");
    const form = screen
      .getByLabelText("Your answer to the pilot")
      .closest("form") as HTMLFormElement;
    fireEvent.submit(form);
    fireEvent.submit(form);
    fireEvent.submit(form);
    expect(onAnswer).toHaveBeenCalledTimes(1);
    release();
    await waitFor(() => expect(screen.getByRole("button", { name: "Send answer" })).toBeDisabled());
  });

  it("keeps the words when the gesture fails, and says why", async () => {
    render(
      <TeamPhone
        team={labTeamDigest("answer")}
        onAnswer={async () => {
          throw new Error("Face ID was refused.");
        }}
      />,
    );
    await userEvent.type(screen.getByLabelText("Your answer to the pilot"), "Use it");
    await userEvent.click(screen.getByRole("button", { name: "Send answer" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Face ID was refused.");
    expect(screen.getByLabelText("Your answer to the pilot")).toHaveValue("Use it");
  });

  it("shows the pilot's question as text, never as markup", () => {
    const digest = labTeamDigest("answer");
    render(
      <TeamPhone
        team={{ ...digest, ask: { n: 3, q: 1, text: "<img src=x onerror=alert(1)> **b**" } }}
        onAnswer={async () => {}}
      />,
    );
    expect(document.querySelector("img")).toBeNull();
    expect(screen.getByText(/<img src=x/)).toBeInTheDocument();
  });
});

describe("on the run's screen", () => {
  it("signs the answer through the command, naming the question", async () => {
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} biometric />);
    await userEvent.type(
      await screen.findByLabelText("Your answer to the pilot"),
      "Use the messages route",
    );
    await userEvent.click(screen.getByRole("button", { name: "Send answer" }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith("code_phone_send", {
        runId: RUN,
        kind: "answer",
        text: "Use the messages route",
        card: 3,
        question: 1,
      }),
    );
  });

  it("does not offer the field on a run this device runs itself", async () => {
    mirrors = [mirror(labTeamDigest("answer"), true)];
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} />);
    expect(await screen.findByText("Answer on your computer.")).toBeInTheDocument();
    expect(screen.queryByLabelText("Your answer to the pilot")).toBeNull();
  });

  it("says what became of a gesture the desk refused", async () => {
    turns = [turn({ outcome: "not_answered:closed" })];
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} biometric />);
    const notes = await screen.findAllByText(/Not kept: the question was already answered/);
    expect(notes.length).toBeGreaterThan(0);
  });

  it("does not show an old answer's word beside a question that is open again", async () => {
    turns = [turn({ outcome: "answered" })];
    render(<CodeRunScreen runId={RUN} onBack={() => {}} onOpenKeys={() => {}} biometric />);
    const panel = await screen.findByRole("region", { name: "Team" });
    expect(within(panel).queryByRole("status")).toBeNull();
    expect(within(panel).getByLabelText("Your answer to the pilot")).toBeInTheDocument();
  });

  it("names every word of the desk in a sentence", () => {
    for (const outcome of [
      "answered",
      "not_answered:closed",
      "not_answered:refused",
      "not_answered:failed",
    ]) {
      expect(turnState(turn({ outcome }))).not.toBe("Waiting for your Mac.");
    }
    expect(turnState(turn({ outcome: null }))).toBe("Waiting for your Mac.");
    // Only one word is a success, and every word is its own sentence.
    const sentences = [
      "answered",
      "not_answered:closed",
      "not_answered:refused",
      "not_answered:failed",
    ].map((outcome) => turnState(turn({ outcome })));
    expect(new Set(sentences).size).toBe(4);
    expect(sentences.slice(1).every((sentence) => sentence.startsWith("Not kept"))).toBe(true);
  });
});
