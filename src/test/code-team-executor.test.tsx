import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { installLabBridge } from "../dev/code-lab-bridge";
import { labTeamView, labTurn, TEAM_MANDATE, teamHandlers } from "../dev/code-lab-team";
import { TeamSurface } from "../components/code/team/TeamSurface";
import events from "../lib/code/team-events.json";
import type { TeamView } from "../lib/code/team";
import { resetTeamLease } from "../lib/code/team-lease";
import { resetTeamTurns, teamTurnState } from "../lib/code/team-turns";

// The window's turns through the desktop's command (lot C7.6): the real
// surface, the real fake bridge, a stand-in desktop. The window hands back a
// line id and nothing else, reports what the desktop answers, and leaves a
// turn that is not its own alone.

type Lab = ReturnType<typeof installLabBridge>;
let lab: Lab;
const calls = (cmd: string) => lab.calls.filter((call) => call.cmd === cmd);
const state: { view: TeamView | null; ready?: boolean } = { view: null };

beforeEach(async () => {
  await resetTeamTurns();
  resetTeamLease();
});
afterEach(async () => {
  cleanup();
  await resetTeamTurns();
  resetTeamLease();
});

describe("the executor", () => {
  it("is registered when the desktop can make turns, and the start is offered then", async () => {
    state.view = null;
    state.ready = true;
    lab = installLabBridge(teamHandlers(state));
    render(<TeamSurface mandateId={TEAM_MANDATE} />);
    await screen.findByText(/Estimate:/);
    const start = screen.getByRole("button", { name: "Start the team" });
    await waitFor(() => expect(start).toBeEnabled());
    expect(calls(events.commands.ready)).toHaveLength(1);
  });

  it("is not registered when the desktop cannot, and no start is offered", async () => {
    state.view = null;
    state.ready = false;
    lab = installLabBridge(teamHandlers(state));
    render(<TeamSurface mandateId={TEAM_MANDATE} />);
    await screen.findByText(/Estimate:/);
    await waitFor(() => expect(calls(events.commands.ready)).toHaveLength(1));
    expect(screen.getByRole("button", { name: "Start the team" })).toBeDisabled();
    expect(screen.getByText(/cannot make the team's turns yet/)).toBeInTheDocument();
  });

  it("hands the desktop the line's id and nothing else, then reports what it answers", async () => {
    state.view = labTeamView("working");
    state.ready = true;
    lab = installLabBridge(teamHandlers(state));
    render(<TeamSurface mandateId={TEAM_MANDATE} />);
    await waitFor(() => expect(calls(events.commands.ready)).toHaveLength(1));
    await waitFor(() => expect(teamTurnState().available).toBe(true));
    // The event carries more (a task, a model, a tree...): none of it is sent back.
    await act(async () => lab.emit(events.turn, labTurn()));
    await waitFor(() => expect(calls(events.commands.report)).toHaveLength(1));
    expect(calls(events.commands.turn)[0].args).toEqual({ lineId: "line-turn-1" });
    expect(calls(events.commands.report)[0].args).toEqual({
      report: {
        lineId: "line-turn-1",
        reply: "Done.",
        session: "run-1",
        costUsd: 0.2,
        inputTokens: 10,
        outputTokens: 5,
        error: null,
      },
    });
  });

  it("leaves a turn that is not its own alone: nothing is reported for it", async () => {
    state.view = labTeamView("working");
    state.ready = true;
    for (const code of [
      "code_team_turn_taken",
      "code_team_turn_not_open",
      "code_team_turn_not_asked",
    ]) {
      lab = installLabBridge({
        ...teamHandlers(state),
        code_team_turn: () => {
          const refused = new Error("not yours") as Error & { code?: string };
          refused.code = code;
          throw refused;
        },
      });
      const { unmount } = render(<TeamSurface mandateId={TEAM_MANDATE} />);
      await waitFor(() => expect(teamTurnState().available).toBe(true));
      await act(async () => lab.emit(events.turn, labTurn()));
      await waitFor(() => expect(calls(events.commands.turn).length).toBeGreaterThan(0));
      await waitFor(() => expect(teamTurnState().running).toEqual([]));
      expect(calls(events.commands.report), code).toHaveLength(0);
      unmount();
      await resetTeamTurns();
      resetTeamLease();
    }
  });

  it("reports a turn the desktop could not make as one that may have been billed", async () => {
    state.view = labTeamView("working");
    state.ready = true;
    lab = installLabBridge({
      ...teamHandlers(state),
      code_team_turn: () => {
        throw new Error("the command line went away");
      },
    });
    render(<TeamSurface mandateId={TEAM_MANDATE} />);
    await waitFor(() => expect(teamTurnState().available).toBe(true));
    await act(async () => lab.emit(events.turn, labTurn()));
    await waitFor(() => expect(calls(events.commands.report)).toHaveLength(1));
    expect(calls(events.commands.report)[0].args).toMatchObject({
      report: { reply: null, costUsd: null, error: "the command line went away" },
    });
  });
});

describe("a mandate that moves two phases", () => {
  it("is shown moving: each report is the desktop's, the surface only reads the rows after it", async () => {
    // A stand-in desktop: a report moves its rows on and says so.
    const view = labTeamView("working");
    state.view = view;
    state.ready = true;
    const phases: string[] = [];
    lab = installLabBridge({
      ...teamHandlers(state),
      code_team_loop_report: () => {
        const next = phases.length === 0 ? "checks" : "control";
        phases.push(next);
        const card = view.cards[3];
        card.status = next === "checks" ? "building" : "checking";
        view.lines.push({
          id: `moved-${phases.length}`,
          taskId: card.id,
          phase: next === "checks" ? "checks" : "control",
          attempt: 0,
          turn: 0,
          role: next === "checks" ? "check_author" : "app",
          state: "settled",
          outcome: next === "checks" ? "adopted" : "green",
          reservedUsd: 0,
          costUsd: 0.2,
          model: "",
          batch: "",
          neverStarted: false,
        });
        lab.emit(events.changed, { mandateId: TEAM_MANDATE });
        return null;
      },
    });
    const user = userEvent.setup();
    render(<TeamSurface mandateId={TEAM_MANDATE} />);
    await waitFor(() => expect(teamTurnState().available).toBe(true));
    await screen.findByText(/4 · Egress journal/);
    expect(screen.getAllByText(/Waiting$/).length).toBeGreaterThan(0);
    await act(async () => lab.emit(events.turn, { ...labTurn(), lineId: "turn-a" }));
    await waitFor(() => expect(phases).toEqual(["checks"]));
    await act(async () => lab.emit(events.turn, { ...labTurn(), lineId: "turn-b" }));
    await waitFor(() => expect(phases).toEqual(["checks", "control"]));
    await waitFor(() =>
      expect(screen.getByText(/Checking · Control · Checks pass/)).toBeInTheDocument(),
    );
    void user;
  });
});
