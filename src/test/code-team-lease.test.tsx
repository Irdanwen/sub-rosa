import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installLabBridge } from "../dev/code-lab-bridge";
import { labTeamView, LAB_QUOTE, TEAM_MANDATE, teamHandlers } from "../dev/code-lab-team";
import { TeamSurface } from "../components/code/team/TeamSurface";
import events from "../lib/code/team-events.json";
import { ensureTeamLease, resetTeamLease } from "../lib/code/team-lease";
import { registerTeamTurnExecutor, resetTeamTurns } from "../lib/code/team-turns";

// The lease the window holds on the team's turns (C7.5 pass 2): the desktop
// sends no turn to a window that has not said it listens. The real surface
// is mounted on the real fake bridge, and what is checked is the order of
// what it sent.

const view = { view: labTeamView("working") as ReturnType<typeof labTeamView> | null };
let lab: ReturnType<typeof installLabBridge>;
const order = () =>
  lab.calls
    .filter((call) =>
      ["plugin:event|listen", events.commands.listen, events.commands.start].includes(call.cmd),
    )
    .map((call) =>
      call.cmd === "plugin:event|listen"
        ? `ear:${String(call.args.event)}`
        : call.cmd === events.commands.listen
          ? `lease:${String(call.args.listening)}`
          : "start",
    );

beforeEach(async () => {
  vi.useRealTimers();
  await resetTeamTurns();
  resetTeamLease();
});
afterEach(async () => {
  cleanup();
  vi.useRealTimers();
  await resetTeamTurns();
  resetTeamLease();
});

function mount(over: Record<string, () => unknown> = {}) {
  lab = installLabBridge({ ...teamHandlers(view), ...over });
  return render(<TeamSurface mandateId={TEAM_MANDATE} />);
}

describe("the lease", () => {
  it("is taken after the listener is in place, never before", async () => {
    mount();
    await waitFor(() => expect(order()).toContain("lease:true"));
    const calls = order();
    expect(calls.indexOf(`ear:${events.turn}`)).toBeGreaterThanOrEqual(0);
    expect(calls.indexOf(`ear:${events.turn}`)).toBeLessThan(calls.indexOf("lease:true"));
  });

  it("is renewed before it runs out, and released when the surface goes", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const { unmount } = mount();
    await vi.waitFor(() => expect(order().filter((c) => c === "lease:true")).toHaveLength(1));
    await act(async () => {
      await vi.advanceTimersByTimeAsync((events.leaseSeconds * 1000) / 3 + 10);
    });
    await vi.waitFor(() => expect(order().filter((c) => c === "lease:true")).toHaveLength(2));
    // The renewal reads no row.
    const status = lab.calls.filter((call) => call.cmd === events.commands.status).length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync((events.leaseSeconds * 1000) / 3 + 10);
    });
    expect(lab.calls.filter((call) => call.cmd === events.commands.status).length).toBe(status);
    unmount();
    await vi.waitFor(() => expect(order().at(-1)).toBe("lease:false"));
  });

  it("is released when the app is hidden, and taken again, rows read again, when it comes back", async () => {
    mount();
    await waitFor(() => expect(order()).toContain("lease:true"));
    const hidden = vi.spyOn(document, "visibilityState", "get");
    hidden.mockReturnValue("hidden");
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await waitFor(() => expect(order().at(-1)).toBe("lease:false"));
    const status = lab.calls.filter((call) => call.cmd === events.commands.status).length;
    hidden.mockReturnValue("visible");
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await waitFor(() => expect(order().at(-1)).toBe("lease:true"));
    await waitFor(() =>
      expect(
        lab.calls.filter((call) => call.cmd === events.commands.status).length,
      ).toBeGreaterThan(status),
    );
    hidden.mockRestore();
  });
});

describe("the start", () => {
  const executor = async () => ({
    reply: "x",
    session: null,
    costUsd: 0,
    inputTokens: null,
    outputTokens: null,
  });

  it("takes the lease, with the listener first, before it asks for the team", async () => {
    registerTeamTurnExecutor(executor);
    view.view = null;
    mount();
    await screen.findByText(/Estimate:/);
    const user = userEvent.setup();
    const button = screen.getByRole("button", { name: "Start the team" });
    await waitFor(() => expect(button).toBeEnabled());
    await user.click(button);
    await waitFor(() => expect(order()).toContain("start"));
    const calls = order();
    expect(calls.indexOf(`ear:${events.turn}`)).toBeLessThan(calls.indexOf("start"));
    expect(calls.indexOf("lease:true")).toBeLessThan(calls.indexOf("start"));
    view.view = labTeamView("working");
  });

  it("says, when the desktop refuses for want of a listening window, that nothing was reserved", async () => {
    registerTeamTurnExecutor(executor);
    view.view = null;
    mount({
      code_team_loop_start: () => {
        const refused = new Error("no surface") as Error & { code?: string };
        refused.code = "code_team_no_surface";
        throw refused;
      },
    });
    await screen.findByText(/Estimate:/);
    const button = screen.getByRole("button", { name: "Start the team" });
    await waitFor(() => expect(button).toBeEnabled());
    await userEvent.setup().click(button);
    expect(
      await screen.findByText(/No window is listening for the team's turns yet/),
    ).toBeInTheDocument();
    view.view = labTeamView("working");
  });
});

void LAB_QUOTE;

describe("the lease held by another window (C7.5 pass 3)", () => {
  it("is said to the person, and never asked again on a clock", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    mount({ [events.commands.listen]: () => ({ listening: false, heldBy: "other" }) });
    await vi.waitFor(() =>
      expect(screen.getByText(/followed in another window/i, { selector: "p" })).toBeTruthy(),
    );
    const asked = () => order().filter((c) => c === "lease:true").length;
    const first = asked();
    expect(first).toBeGreaterThanOrEqual(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(events.leaseSeconds * 1000 * 3);
    });
    expect(asked(), "no renewal on a clock while another window holds it").toBe(first);
  });

  it("says nothing when this window holds it", async () => {
    mount({
      [events.commands.listen]: () => ({ listening: true, leaseSeconds: 45, window: "main" }),
    });
    await waitFor(() => expect(order()).toContain("lease:true"));
    expect(screen.queryByText(/followed in another window/i)).toBeNull();
  });
});

describe("a start made while another window holds the lease", () => {
  it("is told the lease is not this window's", async () => {
    lab = installLabBridge({
      ...teamHandlers(view),
      [events.commands.listen]: () => ({ listening: false, heldBy: "other" }),
    });
    expect(await ensureTeamLease()).toBe(false);
  });
});
