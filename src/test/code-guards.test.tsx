// The run's guards in the app (lot C1.6): the budget beside Code mode's
// buttons, the cards a guard's news raises, and a tool row's full output.

import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
    mocks.listeners.set(name, handler);
    return () => mocks.listeners.delete(name);
  },
}));

import { AgentToolPartRow } from "../components/agent/AgentToolRow";
import { RunGuards } from "../components/code/RunGuards";
import {
  CODE_GUARD_EVENT,
  cardsOf,
  isKeptOutput,
  noteKeptOutputs,
  onRunGuardAction,
  type RunGuardAction,
  type RunGuardStatus,
} from "../lib/code/guards";

const STATUS: RunGuardStatus = {
  runId: "run_1",
  budgetUsd: 2,
  spentUsd: 0.42,
  reached: false,
  metering: "measured",
  defaultBudgetUsd: 2,
};

const KEPT =
  "<persisted-output>\nThis tool result was too large (184,220 characters, 179.9 KB).\nFull output saved to: /var/folders/x/T/hermes-results/call_9.txt\nUse the read_file tool with offset and limit to access specific sections of this output.\n\nPreview (first 7 chars):\nPREVIEW\n...\n</persisted-output>";

beforeEach(() => {
  mocks.invoke.mockReset();
  mocks.listeners.clear();
});

describe("the run's guards", () => {
  it("turn a guard's events into the cards a person reads", () => {
    expect(
      cardsOf([
        {
          type: "loop.detected",
          tool: "terminal",
          count: 3,
          rule: "identical_calls",
          stopped: false,
        },
        {
          type: "loop.detected",
          tool: "read_file",
          count: 2,
          rule: "idempotent_no_progress_block",
          stopped: true,
        },
        { type: "budget.reached", cost_usd: 2.01, budget_usd: 2 },
        { type: "error", message: "x", code: "budget_unenforceable", recoverable: true },
        { type: "error", message: "x", code: "budget_unmetered", recoverable: true },
        { type: "error", message: "x", code: "budget_estimated", recoverable: true },
        { type: "error", message: "x", code: "prices_unavailable", recoverable: true },
        { type: "usage", input_tokens: 1, output_tokens: 1, cached_tokens: 0 },
        { type: "error", message: "x", code: "other", recoverable: true },
      ]),
    ).toEqual([
      { kind: "loop", tool: "terminal", count: 3, engine: false, stopped: false },
      { kind: "loop", tool: "read_file", count: 2, engine: true, stopped: true },
      { kind: "budget", spentUsd: 2.01, budgetUsd: 2 },
      { kind: "unpriced" },
      { kind: "unmetered" },
      { kind: "estimated" },
      { kind: "pricesUnavailable" },
    ]);
  });

  it("show what the run spent against its budget, and change the budget", async () => {
    mocks.invoke.mockImplementation(async (command: string, args: { request: unknown }) => {
      if (command === "code_run_guard") return STATUS;
      if (command === "code_run_set_budget") {
        expect(args.request).toEqual({ sessionId: "s1", budgetUsd: 5 });
        return { ...STATUS, budgetUsd: 5 };
      }
      throw new Error(command);
    });
    render(<RunGuards sessionId="s1" />);
    const budget = await screen.findByRole("button", { name: "$0.42 of $2.00" });
    fireEvent.click(budget);
    const input = screen.getByLabelText("Run budget in dollars");
    fireEvent.change(input, { target: { value: "500" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(screen.getByRole("alert").textContent).toBe("Enter a budget above $0 and at most $100.");
    fireEvent.change(input, { target: { value: "5" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("button", { name: "$0.42 of $5.00" })).toBeTruthy();
  });

  it("raise a card when the assistant repeats itself or reaches the budget, for this chat only", async () => {
    mocks.invoke.mockResolvedValue(STATUS);
    render(<RunGuards sessionId="s1" />);
    await screen.findByRole("button", { name: "$0.42 of $2.00" });
    await waitFor(() => expect(mocks.listeners.has(CODE_GUARD_EVENT)).toBe(true));
    const send = (sessionId: string, events: unknown[], status = STATUS) =>
      act(() => {
        mocks.listeners.get(CODE_GUARD_EVENT)?.({
          payload: { sessionId, runId: "run_1", events, status },
        });
      });
    send("another-chat", [
      {
        type: "loop.detected",
        tool: "terminal",
        count: 3,
        rule: "identical_calls",
        stopped: false,
      },
    ]);
    expect(screen.queryByRole("status")).toBeNull();
    send("s1", [
      {
        type: "loop.detected",
        tool: "terminal",
        count: 3,
        rule: "identical_calls",
        stopped: false,
      },
    ]);
    expect(screen.getByText("The assistant repeats the same action")).toBeTruthy();
    expect(screen.getByText(/It called terminal 3 times in a row/)).toBeTruthy();
    send("s1", [{ type: "budget.reached", cost_usd: 2.01, budget_usd: 2 }], {
      ...STATUS,
      spentUsd: 2.01,
      reached: true,
    });
    expect(screen.getByText("Run budget reached")).toBeTruthy();
    expect(screen.getByText(/spent \$2\.01 of its \$2\.00 budget/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "$2.01 of $2.00" }).dataset.reached).toBe("true");
    fireEvent.click(screen.getAllByRole("button", { name: "Dismiss" })[0]);
    expect(screen.queryByText("The assistant repeats the same action")).toBeNull();
  });

  it("say how the spending is known, and never show an estimate as billed", async () => {
    let status: RunGuardStatus = { ...STATUS, metering: "estimated" };
    mocks.invoke.mockImplementation(async () => status);
    const { unmount } = render(<RunGuards sessionId="s1" />);
    const estimated = await screen.findByRole("button", { name: "≈ $0.42 of $2.00" });
    expect(estimated.getAttribute("title")).toContain("not what was billed");
    unmount();
    status = { ...STATUS, metering: "unmetered" };
    render(<RunGuards sessionId="s1" />);
    const unmetered = await screen.findByRole("button", { name: "Budget not applied" });
    expect(unmetered.getAttribute("title")).toContain("does not report usage");
    expect(screen.queryByText(/\$0\.42/)).toBeNull();
  });

  it("ask the chat's turn to stop or conclude, as the code CLI does", async () => {
    mocks.invoke.mockResolvedValue(STATUS);
    const actions: RunGuardAction[] = [];
    const off = onRunGuardAction((action) => actions.push(action));
    render(<RunGuards sessionId="s1" />);
    await screen.findByRole("button", { name: "$0.42 of $2.00" });
    await waitFor(() => expect(mocks.listeners.has(CODE_GUARD_EVENT)).toBe(true));
    act(() => {
      mocks.listeners.get(CODE_GUARD_EVENT)?.({
        payload: {
          sessionId: "s1",
          runId: "run_1",
          events: [{ type: "budget.reached", cost_usd: 2.01, budget_usd: 2 }],
          status: { ...STATUS, reached: true },
          stop: false,
          steer: "The run budget is reached.",
        },
      });
      mocks.listeners.get(CODE_GUARD_EVENT)?.({
        payload: { sessionId: "s1", runId: "run_1", events: [], status: STATUS, stop: true },
      });
      mocks.listeners.get(CODE_GUARD_EVENT)?.({
        payload: { sessionId: "other", runId: "run_2", events: [], status: STATUS, stop: true },
      });
    });
    off();
    expect(actions).toEqual([
      { kind: "steer", sessionId: "s1", text: "The run budget is reached." },
      { kind: "stop", sessionId: "s1" },
    ]);
  });

  it("offer the full output only on a row whose result the runtime kept in a file", async () => {
    expect(isKeptOutput(KEPT)).toBe(true);
    expect(isKeptOutput("a short result")).toBe(false);
    mocks.invoke.mockImplementation(async (command: string, args: { request: unknown }) => {
      expect(command).toBe("code_full_output");
      expect(args.request).toEqual({ toolCallId: "call_9" });
      return { text: "the whole output", truncated: true };
    });
    const { rerender } = render(
      <AgentToolPartRow
        part={{
          type: "tool",
          id: "call_8",
          name: "Run Command",
          text: "short",
          status: "complete",
        }}
      />,
    );
    expect(screen.queryByRole("button", { name: "See the full output" })).toBeNull();
    rerender(
      <AgentToolPartRow
        part={{ type: "tool", id: "call_9", name: "Run Command", text: KEPT, status: "complete" }}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "See the full output" }));
    expect(await screen.findByText("the whole output")).toBeTruthy();
    expect(screen.getByText("Only the first megabyte is shown.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Hide the full output" }));
    expect(screen.queryByText("the whole output")).toBeNull();
  });

  it("offer it on a live row once the run's guards say the output was kept", () => {
    render(
      <AgentToolPartRow
        part={{ type: "tool", id: "call_live", name: "Run Command", text: "", status: "complete" }}
      />,
    );
    expect(screen.queryByRole("button", { name: "See the full output" })).toBeNull();
    act(() => {
      noteKeptOutputs([{ type: "tool.output_saved", call_id: "call_other", path: "/t/x.txt" }]);
    });
    expect(screen.queryByRole("button", { name: "See the full output" })).toBeNull();
    act(() => {
      noteKeptOutputs([{ type: "tool.output_saved", call_id: "call_live", path: "/t/y.txt" }]);
    });
    expect(screen.getByRole("button", { name: "See the full output" })).toBeTruthy();
  });

  it("say so when the runtime no longer keeps the output", async () => {
    mocks.invoke.mockResolvedValue(null);
    render(
      <AgentToolPartRow
        part={{ type: "tool", id: "call_9", name: "Run Command", text: KEPT, status: "complete" }}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "See the full output" }));
    expect(
      await screen.findByText("The full output is no longer kept on this computer."),
    ).toBeTruthy();
  });
});
