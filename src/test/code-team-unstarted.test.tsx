import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { installLabBridge } from "../dev/code-lab-bridge";
import { labTeamView, TEAM_MANDATE, teamHandlers } from "../dev/code-lab-team";
import { TeamSurface } from "../components/code/team/TeamSurface";
import { applyLocale } from "../lib/i18n";
import type { TeamView } from "../lib/code/team";
import { resetTeamTurns } from "../lib/code/team-turns";

// Pass 6: the audit's tests of pass 5, adopted. The label of a turn given up on is shown where the lines are shown, and the
// runtime wait is said in the person's language.
const state: { view: TeamView | null } = { view: null };
beforeEach(async () => {
  await resetTeamTurns();
});
afterEach(async () => {
  cleanup();
  applyLocale("en");
  await resetTeamTurns();
});

function givenUp(): TeamView {
  const view = labTeamView("working");
  return {
    ...view,
    lines: view.lines.map((line) => ({ ...line, outcome: "silent", neverStarted: true })),
  };
}

describe("a turn the loop gave up on", () => {
  it("reads 'Did not start' in the queue, never 'Nothing readable'", async () => {
    state.view = givenUp();
    installLabBridge(teamHandlers(state));
    render(<TeamSurface mandateId={TEAM_MANDATE} />);
    const queue = await screen.findByRole("region", { name: "Tasks" });
    expect(within(queue).getAllByText(/Did not start/).length).toBeGreaterThan(0);
    expect(within(queue).queryByText(/Nothing readable/)).toBeNull();
  });

  it("reads 'Did not start' in the lanes' summaries and in their turns", async () => {
    state.view = givenUp();
    installLabBridge(teamHandlers(state));
    render(<TeamSurface mandateId={TEAM_MANDATE} />);
    const user = userEvent.setup();
    const coder = await screen.findByRole("button", { name: /Coder/ });
    expect(coder.textContent ?? "").toMatch(/Did not start/);
    await user.click(coder);
    await screen.findByText(/Handoff: added the route/);
    const turn = document.querySelector(".team-lane-turn .team-note");
    expect(turn?.textContent ?? "").toMatch(/Did not start/);
    const checks = await screen.findByRole("button", { name: /Checks/ });
    expect(checks.textContent ?? "").toMatch(/Did not start/);
  });

  it("says a runtime that does not start in the person's language", async () => {
    applyLocale("fr");
    state.view = {
      ...labTeamView("working"),
      waitsFor: { kind: "runtime", why: "The agent runtime did not answer when it was started." },
    };
    installLabBridge(teamHandlers(state));
    render(<TeamSurface mandateId={TEAM_MANDATE} />);
    expect(await screen.findByText(/Le runtime de l'agent ne démarre pas/)).toBeInTheDocument();
    expect(screen.queryByText(/did not answer when it was started/)).toBeNull();
    expect(screen.getByText(/n'a pas répondu à son démarrage/)).toBeInTheDocument();
  });

  it("says a lock that cannot be taken in the person's language, not that another run is using the folder", async () => {
    applyLocale("fr");
    state.view = {
      ...labTeamView("working"),
      waitsFor: {
        kind: "refused",
        why: "The team cannot take the lock of its data folder. Check that the folder can be written.",
      },
    };
    installLabBridge(teamHandlers(state));
    render(<TeamSurface mandateId={TEAM_MANDATE} />);
    expect(
      await screen.findByText(/ne peut pas prendre le verrou de son dossier/),
    ).toBeInTheDocument();
    expect(screen.queryByText(/The team cannot take the lock/)).toBeNull();
    expect(screen.queryByText(/Un autre lancement/)).toBeNull();
  });
});
