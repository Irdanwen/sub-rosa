import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { installLabBridge } from "../dev/code-lab-bridge";
import {
  labTeamDigest,
  labTeamView,
  LAB_QUOTE,
  labTurn,
  TEAM_MANDATE,
  type TeamScenario,
  teamHandlers,
} from "../dev/code-lab-team";
import { TeamPhone } from "../components/mobile/screens/code/TeamPhone";
import TeamPanel from "../components/code/team/TeamPanel";
import { TeamSurface } from "../components/code/team/TeamSurface";
import { CodeSpaceTeam } from "../components/sidebar/code-space-team";
import { applyLocale } from "../lib/i18n";
import {
  outcomeLabel,
  parseTeamView,
  TEAM_CHANGED_EVENT,
  TEAM_EVENT,
  type TeamView,
} from "../lib/code/team";
import { registerTeamTurnExecutor, resetTeamTurns, teamTurnState } from "../lib/code/team-turns";

// The team's surface on the real components and the real fake bridge (lot
// C7.6): what it shows of the rows, the gestures it sends, and what it
// never does (a phase, a clock, a model's text as anything but text).

type Lab = ReturnType<typeof installLabBridge>;
let lab: Lab;
const state: {
  view: TeamView | null;
  quote?: typeof LAB_QUOTE;
  planned?: Record<string, string>;
  plannedReason?: Record<string, string>;
} = { view: null };

function mount(
  scenario: TeamScenario | null,
  quote?: typeof LAB_QUOTE,
  planned?: Record<string, string>,
  plannedReason?: Record<string, string>,
) {
  state.view = scenario ? labTeamView(scenario) : null;
  state.quote = quote;
  state.planned = planned;
  state.plannedReason = plannedReason;
  lab = installLabBridge(teamHandlers(state));
  return render(<TeamSurface mandateId={TEAM_MANDATE} />);
}

const calls = (cmd: string) => lab.calls.filter((call) => call.cmd === cmd);

beforeEach(async () => {
  await resetTeamTurns();
});
afterEach(async () => {
  cleanup();
  await resetTeamTurns();
});

describe("the bar of the roles", () => {
  it("shows each role with its model, its declared privacy and what it cost", async () => {
    mount("working");
    const bar = await screen.findByRole("region", { name: "Roles of the team" });
    const coder = within(bar).getByText("Coder").closest("li") as HTMLElement;
    expect(within(coder).getByText("kimi-k2-7-code")).toBeInTheDocument();
    expect(within(coder).getByText("Private mode")).toBeInTheDocument();
    expect(within(coder).getByText(/\$0\.64 of \$2\.25/)).toBeInTheDocument();
    expect(within(coder).getByText(/\$0\.12 held for a call/)).toBeInTheDocument();
    const pilot = within(bar).getByText("Pilot").closest("li") as HTMLElement;
    expect(within(pilot).getByText("E2EE")).toBeInTheDocument();
  });

  it("says nothing more than the catalog declares", async () => {
    mount("working");
    const bar = await screen.findByRole("region", { name: "Roles of the team" });
    // deepseek-v4-pro has no privacy policy in the catalog: not stated, and
    // never a guarantee the operator did not give.
    const objection = within(bar).getByText("Objection").closest("li") as HTMLElement;
    expect(within(objection).getByText("Privacy not stated")).toBeInTheDocument();
    expect(bar.textContent ?? "").not.toMatch(/\bTEE\b/);
  });

  it("says what may have been billed, only when a call never came back", async () => {
    mount("working");
    await screen.findByText("Tasks");
    expect(screen.queryByText(/may have been billed/)).toBeNull();
    cleanup();
    mount("lost");
    expect(await screen.findByText(/\$0\.24 may have been billed/)).toBeInTheDocument();
  });
});

describe("the queue", () => {
  it("lists every task with what its rows say, and the reprise it is on", async () => {
    mount("working");
    const queue = await screen.findByRole("region", { name: "Tasks" });
    expect(within(queue).getAllByRole("button")).toHaveLength(5);
    expect(within(queue).getByText(/Route \/v1\/messages/)).toBeInTheDocument();
    expect(within(queue).getByText(/retry 1 of 2/)).toBeInTheDocument();
  });

  it("shows a task the coder used up as waiting for the pilot", async () => {
    mount("decision");
    const queue = await screen.findByRole("region", { name: "Tasks" });
    expect(within(queue).getByText(/Waiting for the pilot/)).toBeInTheDocument();
    expect(within(queue).getByText(/retry 2 of 2/)).toBeInTheDocument();
  });
});

describe("the lanes", () => {
  it("are folded until opened, and read their text only then", async () => {
    mount("working");
    const user = userEvent.setup();
    await screen.findByText("Tasks");
    expect(calls("code_team_loop_lane")).toHaveLength(0);
    await user.click(await screen.findByRole("button", { name: /Coder/ }));
    await waitFor(() => expect(calls("code_team_loop_lane").length).toBeGreaterThan(0));
    expect(await screen.findByText(/Handoff: added the route/)).toBeInTheDocument();
  });

  it("show a model's text as text: no element, no link, no markup", async () => {
    const { container } = mount("working");
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: /Coder/ }));
    const text = await screen.findByText(/Handoff: added the route/);
    expect(text.textContent).toContain("<img src=x onerror=alert(1)>");
    expect(text.textContent).toContain("[open](https://example.com/phish)");
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("a")).toBeNull();
    expect(container.querySelector("[onerror]")).toBeNull();
  });
});

describe("the verdict", () => {
  it("reads criterion by criterion, each with its proof, and what was done unasked", async () => {
    const { container } = mount("working");
    const verdict = await screen.findByRole("region", { name: "Verdict" });
    expect(within(verdict).getAllByText("Held").length).toBeGreaterThan(0);
    expect(within(verdict).getByText("Not held")).toBeInTheDocument();
    expect(
      within(verdict).getByText(/passthrough_caps.rs:41, cap_blocks_new_request/),
    ).toBeInTheDocument();
    expect(within(verdict).getByText("Done without being asked")).toBeInTheDocument();
    expect(within(verdict).getByText(/egress.rs without being asked/)).toBeInTheDocument();
    expect(container.querySelector("a")).toBeNull();
  });
});

describe("the pilot", () => {
  it("offers no answer and no decision while the team just works", async () => {
    mount("working");
    await screen.findByText("Tasks");
    expect(screen.queryByLabelText("Answer the pilot")).toBeNull();
    expect(screen.queryByLabelText(/new cards/)).toBeNull();
    expect(calls("code_team_loop_decide")).toHaveLength(0);
  });

  it("records the answer, then resumes by the checked path, in that order", async () => {
    mount("answer");
    const user = userEvent.setup();
    const box = await screen.findByLabelText("Answer the pilot");
    await user.type(box, "Cut the stream.");
    await user.click(screen.getByRole("button", { name: "Send your answer" }));
    await waitFor(() => expect(calls("code_team_loop_decide")).toHaveLength(1));
    const order = lab.calls
      .map((call) => call.cmd)
      .filter((cmd) => cmd === "code_team_card_answer" || cmd === "code_team_loop_decide");
    expect(order).toEqual(["code_team_card_answer", "code_team_loop_decide"]);
    expect(calls("code_team_card_answer")[0].args).toMatchObject({
      taskId: "task-3",
      question: 1,
      text: "Cut the stream.",
    });
    expect(calls("code_team_loop_decide")[0].args).toMatchObject({
      mandateId: TEAM_MANDATE,
      action: "resume",
    });
  });

  it("sends a replan for the task the coder gave back, and a stop", async () => {
    mount("decision");
    const user = userEvent.setup();
    const box = await screen.findByLabelText("The pilot's new cards for this task");
    await user.type(box, "cards");
    await user.click(screen.getByRole("button", { name: "Replace the task with these cards" }));
    await waitFor(() => expect(calls("code_team_loop_decide")).toHaveLength(1));
    expect(calls("code_team_loop_decide")[0].args).toMatchObject({
      action: "replan",
      taskId: "task-3",
      text: "cards",
    });
    await user.click(screen.getByRole("button", { name: "Stop the team" }));
    await waitFor(() => expect(calls("code_team_loop_decide")).toHaveLength(2));
    expect(calls("code_team_loop_decide")[1].args).toMatchObject({ action: "stop" });
  });

  it("does not offer a stop while the team is not waiting for the person", async () => {
    mount("working");
    const stop = await screen.findByRole("button", { name: "Stop the team" });
    expect(stop).toBeDisabled();
  });
});

describe("the start", () => {
  it("says which seat runs another model than the one the team ships, with both names", async () => {
    mount(null, undefined, { builder_1: "kimi-k3-1-pro" });
    const note = await screen.findByRole("note");
    expect(note.textContent).toBe(
      "kimi-k2-7-code takes this seat: kimi-k3-1-pro is not served any more.",
    );
    expect(screen.getAllByRole("note")).toHaveLength(1);
  });

  it("says a first model that is still served but no longer declared private apart from one that is gone", async () => {
    mount(null, undefined, { builder_1: "kimi-k3-1-pro" }, { builder_1: "not_private" });
    const note = await screen.findByRole("note");
    expect(note.textContent).toBe(
      "kimi-k2-7-code takes this seat: kimi-k3-1-pro is no longer declared private by the operator.",
    );
    expect(note.textContent).not.toContain("not served");
  });

  it("says the replaced seat in every language, the confidentiality reason apart", async () => {
    const sentences = new Set<string>();
    try {
      for (const [locale, reason, expected] of [
        ["fr", "not_served", "n'est plus servi"],
        ["fr", "not_private", "n'est plus déclaré privé"],
        ["de", "not_private", "nicht mehr als privat"],
        ["es", "not_private", "ya no está declarado privado"],
        ["it", "not_private", "non è più dichiarato privato"],
        ["pt-BR", "not_private", "não é mais declarado privado"],
      ] as const) {
        applyLocale(locale);
        mount(null, undefined, { builder_1: "kimi-k3-1-pro" }, { builder_1: reason });
        const note = await screen.findByRole("note");
        expect(note.textContent, `${locale} ${reason}`).toContain(expected);
        expect(note.textContent).toContain("kimi-k3-1-pro");
        expect(note.textContent).not.toContain("{");
        sentences.add(note.textContent ?? "");
        cleanup();
      }
    } finally {
      applyLocale("en");
    }
    expect(sentences.size).toBe(6);
  });

  it("says nothing of a seat that runs the model the team ships", async () => {
    mount(null);
    await screen.findByRole("button", { name: "Start the team" });
    await screen.findByText(/Estimate:/);
    expect(screen.queryByRole("note")).toBeNull();
  });

  it("shows the quote by role before it offers the start, and starts nothing alone", async () => {
    mount(null);
    const start = await screen.findByRole("button", { name: "Start the team" });
    expect(await screen.findByText(/Estimate: \$1\.94, to be measured/)).toBeInTheDocument();
    expect(screen.getAllByText(/\$1\.40/).length).toBeGreaterThan(0);
    expect(start).toBeDisabled();
    expect(calls("code_team_loop_start")).toHaveLength(0);
  });

  it("is offered only when the window can make the team's turns", async () => {
    mount(null);
    const user = userEvent.setup();
    const start = await screen.findByRole("button", { name: "Start the team" });
    await screen.findByText(/Estimate:/);
    expect(await screen.findByText(/cannot make the team's turns yet/)).toBeInTheDocument();
    await user.click(start);
    expect(calls("code_team_loop_start")).toHaveLength(0);
    cleanup();
    registerTeamTurnExecutor(async () => ({
      reply: "x",
      session: null,
      costUsd: 0,
      inputTokens: null,
      outputTokens: null,
    }));
    mount(null);
    await screen.findByText(/Estimate:/);
    const ready = screen.getByRole("button", { name: "Start the team" });
    await waitFor(() => expect(ready).toBeEnabled());
    await user.click(ready);
    await waitFor(() => expect(calls("code_team_loop_start")).toHaveLength(1));
    expect(calls("code_team_loop_start")[0].args).toMatchObject({
      mandateId: TEAM_MANDATE,
      composition: "confidential",
      confirmed: false,
    });
  });

  it("offers nothing to start until the quote has come back, even when the window can make turns", async () => {
    registerTeamTurnExecutor(async () => ({
      reply: "x",
      session: null,
      costUsd: 0,
      inputTokens: null,
      outputTokens: null,
    }));
    state.view = null;
    let release: (value: unknown) => void = () => undefined;
    const slow = new Promise((resolve) => {
      release = resolve;
    });
    lab = installLabBridge({ ...teamHandlers(state), code_team_loop_quote: () => slow });
    render(<TeamSurface mandateId={TEAM_MANDATE} />);
    const start = await screen.findByRole("button", { name: "Start the team" });
    await screen.findByRole("list", { name: "Tasks" });
    expect(screen.queryByText(/Estimate:/)).toBeNull();
    expect(start).toBeDisabled();
    await userEvent.setup().click(start);
    expect(calls("code_team_loop_start")).toHaveLength(0);
    await act(async () => release(LAB_QUOTE));
    await waitFor(() => expect(start).toBeEnabled());
    expect(screen.getByText(/Estimate: \$1\.94/)).toBeInTheDocument();
  });

  it("needs the person's yes to a quote above the cards' budgets", async () => {
    registerTeamTurnExecutor(async () => ({
      reply: "x",
      session: null,
      costUsd: 0,
      inputTokens: null,
      outputTokens: null,
    }));
    mount(null, { ...LAB_QUOTE, overBudget: true, budgetUsd: 1 });
    const user = userEvent.setup();
    await screen.findByText(/Estimate:/);
    const start = screen.getByRole("button", { name: "Start the team" });
    expect(start).toBeDisabled();
    await user.click(screen.getByRole("checkbox"));
    await waitFor(() => expect(start).toBeEnabled());
    await user.click(start);
    await waitFor(() => expect(calls("code_team_loop_start")).toHaveLength(1));
    expect(calls("code_team_loop_start")[0].args).toMatchObject({ confirmed: true });
  });
});

describe("what makes it read again", () => {
  it("reads the rows on both events and when the window comes back, never on a clock", async () => {
    mount("working");
    await screen.findByText("Tasks");
    const base = calls("code_team_loop_status").length;
    await act(async () => lab.emit(TEAM_EVENT, labTurn()));
    await waitFor(() => expect(calls("code_team_loop_status").length).toBe(base + 1));
    await act(async () => lab.emit(TEAM_CHANGED_EVENT, { mandateId: TEAM_MANDATE }));
    await waitFor(() => expect(calls("code_team_loop_status").length).toBe(base + 2));
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await waitFor(() => expect(calls("code_team_loop_status").length).toBe(base + 3));
  });

  it("shows a loop it cannot read whole as not readable, never in part", async () => {
    state.view = { ...labTeamView("working"), status: "dreaming" as never };
    lab = installLabBridge(teamHandlers(state));
    render(<TeamSurface mandateId={TEAM_MANDATE} />);
    expect(await screen.findByRole("button", { name: "Start the team" })).toBeInTheDocument();
    expect(screen.queryByText("Tasks")).toBeNull();
  });
});

describe("what the team waits for", () => {
  const waiting = (waitsFor: TeamView["waitsFor"]) => {
    state.view = { ...labTeamView("working"), waitsFor };
    lab = installLabBridge(teamHandlers(state));
    return render(<TeamSurface mandateId={TEAM_MANDATE} />);
  };

  it("says a place held by another turn of a team, and the chats' own when they hold them", async () => {
    waiting({ kind: "place", chats: 0, team: 1 });
    expect(
      await screen.findByText(/Another turn of a team is running, and a team holds only one place/),
    ).toBeInTheDocument();
    cleanup();
    waiting({ kind: "place", chats: 2, team: 0 });
    expect(await screen.findByText(/Two chats in Code mode hold the places/)).toBeInTheDocument();
    expect(screen.queryByText(/Another turn of a team/)).toBeNull();
    cleanup();
    waiting({ kind: "place", chats: 1, team: 0 });
    expect(
      await screen.findByText(/No place is free for the team's next turn yet/),
    ).toBeInTheDocument();
  });

  it("says a turn that could not start, with its reason and a word on the bill", async () => {
    waiting({ kind: "start", why: "The data folder is held by another run." });
    expect(
      await screen.findByText(
        "The team's next turn could not start yet, and nothing was billed. It will be tried again. Reason: The data folder is held by another run.",
      ),
    ).toBeInTheDocument();
  });

  it("says a refusal that will not pass as such, not as a wait", async () => {
    waiting({ kind: "refused", why: "The data folder is not admissible." });
    expect(
      await screen.findByText(
        "The team's next turn cannot start, and waiting will not change that. Nothing was billed. After a few tries the team stops. Reason: The data folder is not admissible.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText(/It will be tried again/)).toBeNull();
  });

  it("says a runtime that does not start, and that the team stops after a few tries", async () => {
    waiting({ kind: "runtime", why: "The agent runtime did not answer when it was started." });
    expect(
      await screen.findByText(
        "The agent runtime does not start, so the team's next turn cannot begin. Nothing was billed. It is tried again a few times, then the team stops. Reason: The agent runtime did not answer when it was started.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText(/waiting will not change that/)).toBeNull();
  });

  it("does not repeat that waiting will not change a refusal that will not pass", async () => {
    waiting({
      kind: "refused",
      why: "The team cannot keep its data in this folder, because the agent could rewrite what is kept there.",
    });
    const note = await screen.findByText(/cannot start, and waiting will not change that/);
    expect(note.textContent?.match(/waiting will not change that/gi)).toHaveLength(1);
  });

  it("says a turn given up on did not start, not that the agent said nothing", () => {
    expect(outcomeLabel("silent")).toBe("Nothing readable");
    expect(outcomeLabel("silent", true)).toBe("Did not start");
    expect(outcomeLabel("ok", true)).toBe("Done");
  });

  it("says the cause in the person's language when the catalog knows the sentence", async () => {
    applyLocale("fr");
    try {
      waiting({
        kind: "start",
        why: "Another run is using the team's data folder.",
      });
      expect(
        await screen.findByText(/Un autre lancement utilise le dossier de données de l'équipe/),
      ).toBeInTheDocument();
      expect(screen.queryByText(/Another run is using/)).toBeNull();
    } finally {
      applyLocale("en");
    }
  });

  it("says the cause of a refusal that will not pass in the person's language", async () => {
    applyLocale("fr");
    try {
      waiting({
        kind: "refused",
        why: "The team cannot keep its data in this folder, because the agent could rewrite what is kept there.",
      });
      expect(
        await screen.findByText(/L'équipe ne peut pas garder ses données dans ce dossier/),
      ).toBeInTheDocument();
      expect(screen.queryByText(/The team cannot keep its data/)).toBeNull();
    } finally {
      applyLocale("en");
    }
  });

  it("says the reason a stopped team gives in the person's language", async () => {
    applyLocale("fr");
    try {
      state.view = {
        ...labTeamView("working"),
        status: "failed",
        waiting:
          "The agent runtime does not start. The team stopped after a few tries, and nothing was billed.",
        waitsFor: null,
      };
      lab = installLabBridge(teamHandlers(state));
      render(<TeamSurface mandateId={TEAM_MANDATE} />);
      expect(
        await screen.findByText(/Le runtime de l'agent ne démarre pas\. L'équipe s'est arrêtée/),
      ).toBeInTheDocument();
    } finally {
      applyLocale("en");
    }
  });

  it("says nothing when the team waits for nothing of the kind", async () => {
    waiting(null);
    await screen.findByText("Tasks");
    expect(
      screen.queryByText(/hold the places|holds only one place|could not start yet/),
    ).toBeNull();
  });

  it("is told by the loop's event, and reads the rows again only then, never on a clock", async () => {
    waiting(null);
    await screen.findByText("Tasks");
    const base = calls("code_team_loop_status").length;
    state.view = { ...labTeamView("working"), waitsFor: { kind: "place", chats: 2, team: 0 } };
    await act(async () => lab.emit(TEAM_CHANGED_EVENT, { mandateId: TEAM_MANDATE }));
    expect(await screen.findByText(/Two chats in Code mode hold the places/)).toBeInTheDocument();
    expect(calls("code_team_loop_status").length).toBe(base + 1);
    // Nothing reads it again by itself.
    await new Promise((resolve) => setTimeout(resolve, 150));
    expect(calls("code_team_loop_status").length).toBe(base + 1);
  });

  it("says the folder is treated as not approved, before and after the start", async () => {
    mount("working");
    expect(
      await screen.findByText(/The team treats this folder as not approved/),
    ).toBeInTheDocument();
    cleanup();
    mount(null, LAB_QUOTE);
    expect(
      await screen.findByText(/The team treats this folder as not approved/),
    ).toBeInTheDocument();
  });

  it("refuses a wait this build cannot read, and the view with it", () => {
    const base = labTeamView("working");
    expect(parseTeamView({ ...base, waitsFor: { kind: "dreaming" } })).toBeNull();
    expect(
      parseTeamView({ ...base, waitsFor: { kind: "place", chats: "two", team: 0 } }),
    ).toBeNull();
    // A reason that is not a sentence is not a reason (the reading is closed).
    for (const kind of ["start", "refused", "runtime"]) {
      expect(parseTeamView({ ...base, waitsFor: { kind, why: 5 } })).toBeNull();
      expect(parseTeamView({ ...base, waitsFor: { kind } })).toBeNull();
    }
    expect(parseTeamView({ ...base, waitsFor: { kind: "refused", why: "No." } })?.waitsFor).toEqual(
      {
        kind: "refused",
        why: "No.",
      },
    );
    // A desktop that says nothing of it reads as waiting for nothing.
    const { waitsFor: _none, ...without } = base;
    expect(parseTeamView(without)?.waitsFor).toBeNull();
  });
});

describe("the dock's tab", () => {
  it("finds the mandate of the chat's session", async () => {
    state.view = labTeamView("working");
    lab = installLabBridge({
      ...teamHandlers(state),
      council_cycle_for_session: () => ({ id: TEAM_MANDATE }),
    });
    render(<TeamPanel sessionId="s1" />);
    expect(await screen.findByRole("region", { name: "Roles of the team" })).toBeInTheDocument();
    expect(calls("council_cycle_for_session")[0].args).toEqual({ sessionId: "s1" });
  });

  it("says a chat with no mandate has no team yet", async () => {
    lab = installLabBridge({ ...teamHandlers(state), council_cycle_for_session: () => null });
    render(<TeamPanel sessionId="s1" />);
    expect(await screen.findByText(/starts from a mandate the council issued/)).toBeInTheDocument();
  });
});

describe("on the phone", () => {
  it("shows the queue and a question of the pilot, and offers no gesture", () => {
    const { container } = render(<TeamPhone team={labTeamDigest("answer")} />);
    expect(screen.getByRole("region", { name: "Team" })).toBeInTheDocument();
    expect(screen.getByText(/Should a low balance cut a stream/)).toBeInTheDocument();
    expect(screen.getByText("Answer on your computer.")).toBeInTheDocument();
    expect(container.querySelector("button, textarea, input, a")).toBeNull();
  });

  it("says a turn given up on did not start on the phone too, as the desktop does (pass 6, D4)", () => {
    const digest = labTeamDigest("answer");
    const task = { ...digest.tasks[0], phase: "code", outcome: "unstarted" };
    const { container } = render(<TeamPhone team={{ ...digest, tasks: [task] }} />);
    expect(container.textContent ?? "").toMatch(/Did not start/);
    expect(container.textContent ?? "").not.toMatch(/Nothing readable/);
    expect(outcomeLabel("unstarted")).toBe(outcomeLabel("silent", true));
  });

  it("reads a line only whole, with its neverStarted flag (pass 6, D3)", () => {
    const view = labTeamView("working");
    expect(parseTeamView(view)).not.toBeNull();
    const { neverStarted: _flag, ...bare } = view.lines[0];
    expect(parseTeamView({ ...view, lines: [bare, ...view.lines.slice(1)] })).toBeNull();
  });

  it("shows nothing of a digest from a later build, and says so", () => {
    render(
      <TeamPhone
        team={{ ...labTeamDigest("answer"), v: 2, ask: { n: 3, q: 1, text: "SECRET QUESTION" } }}
      />,
    );
    expect(screen.getByText(/cannot be read on the phone/)).toBeInTheDocument();
    expect(screen.queryByText(/SECRET QUESTION/)).toBeNull();
  });

  it("fails closed on a digest it cannot read whole", () => {
    render(<TeamPhone team={{ status: "running" }} />);
    expect(screen.getByText(/cannot be read on the phone/)).toBeInTheDocument();
    expect(screen.queryByText("Tasks")).toBeNull();
  });
});

describe("the team's place in the Code space", () => {
  it("draws nothing while no turn is asked, then says the team works while one is made", async () => {
    lab = installLabBridge(teamHandlers(state));
    const view = render(<CodeSpaceTeam />);
    expect(view.container).toBeEmptyDOMElement();
    let finish: () => void = () => {};
    registerTeamTurnExecutor(
      () =>
        new Promise((resolve) => {
          finish = () =>
            resolve({
              reply: "Done.",
              session: "s-9",
              costUsd: 0,
              inputTokens: 1,
              outputTokens: 1,
            });
        }),
    );
    const { startTeamTurns } = await import("../lib/code/team-turns");
    await startTeamTurns();
    await act(async () => lab.emit(TEAM_EVENT, labTurn()));
    expect(await screen.findByText("The team is working.")).toBeInTheDocument();
    await act(async () => finish());
    await waitFor(() => expect(view.container).toBeEmptyDOMElement());
  });

  it("says the team waits when this window cannot make its turns", async () => {
    lab = installLabBridge(teamHandlers(state));
    render(<CodeSpaceTeam />);
    const { startTeamTurns } = await import("../lib/code/team-turns");
    await startTeamTurns();
    await act(async () => lab.emit(TEAM_EVENT, labTurn()));
    expect(
      await screen.findByText(
        "This window cannot make the team's turns, so the team waits. Nothing was billed for them.",
      ),
    ).toBeInTheDocument();
  });
});

describe("the window's turns", () => {
  it("make the turn the desktop asked for and report it, whole, by the command", async () => {
    lab = installLabBridge(teamHandlers(state));
    const made: string[] = [];
    registerTeamTurnExecutor(async (turn) => {
      made.push(turn.lineId);
      return { reply: "Done.", session: "s-9", costUsd: 0.2, inputTokens: 10, outputTokens: 5 };
    });
    const { startTeamTurns } = await import("../lib/code/team-turns");
    await startTeamTurns();
    await act(async () => lab.emit(TEAM_EVENT, labTurn()));
    await waitFor(() => expect(calls("code_team_loop_report")).toHaveLength(1));
    expect(made).toEqual(["line-turn-1"]);
    expect(calls("code_team_loop_report")[0].args).toEqual({
      report: {
        lineId: "line-turn-1",
        reply: "Done.",
        session: "s-9",
        costUsd: 0.2,
        inputTokens: 10,
        outputTokens: 5,
        error: null,
      },
    });
  });

  it("report a turn that failed as failed, with nothing said of its cost", async () => {
    lab = installLabBridge(teamHandlers(state));
    registerTeamTurnExecutor(async () => {
      throw new Error("the runtime went away");
    });
    const { startTeamTurns } = await import("../lib/code/team-turns");
    await startTeamTurns();
    await act(async () => lab.emit(TEAM_EVENT, labTurn()));
    await waitFor(() => expect(calls("code_team_loop_report")).toHaveLength(1));
    expect(calls("code_team_loop_report")[0].args).toEqual({
      report: {
        lineId: "line-turn-1",
        reply: null,
        session: null,
        costUsd: null,
        inputTokens: null,
        outputTokens: null,
        error: "the runtime went away",
      },
    });
  });

  it("say a turn never started, so that the desktop keeps it and does not settle it as a silence", async () => {
    lab = installLabBridge(teamHandlers(state));
    registerTeamTurnExecutor(async () => ({
      reply: null,
      session: null,
      costUsd: 0,
      inputTokens: null,
      outputTokens: null,
      error: "No runtime is free for the team's turn.",
      notStarted: true,
    }));
    const { startTeamTurns } = await import("../lib/code/team-turns");
    await startTeamTurns();
    await act(async () => lab.emit(TEAM_EVENT, labTurn()));
    await waitFor(() => expect(calls("code_team_loop_report")).toHaveLength(1));
    expect(calls("code_team_loop_report")[0].args).toEqual({
      report: {
        lineId: "line-turn-1",
        reply: null,
        session: null,
        costUsd: 0,
        inputTokens: null,
        outputTokens: null,
        error: "No runtime is free for the team's turn.",
        notStarted: true,
      },
    });
  });

  it("never report a turn they did not make, and say so", async () => {
    lab = installLabBridge(teamHandlers(state));
    const { startTeamTurns } = await import("../lib/code/team-turns");
    await startTeamTurns();
    await act(async () => lab.emit(TEAM_EVENT, labTurn()));
    await waitFor(() => expect(teamTurnState().unmade).toEqual(["line-turn-1"]));
    expect(calls("code_team_loop_report")).toHaveLength(0);
  });

  it("make a turn once when the same one is asked twice, and ignore what is not a turn", async () => {
    lab = installLabBridge(teamHandlers(state));
    let release: () => void = () => undefined;
    let count = 0;
    registerTeamTurnExecutor(async () => {
      count += 1;
      await new Promise<void>((resolve) => {
        release = resolve;
      });
      return { reply: "x", session: null, costUsd: 0.1, inputTokens: null, outputTokens: null };
    });
    const { startTeamTurns } = await import("../lib/code/team-turns");
    await startTeamTurns();
    await act(async () => lab.emit(TEAM_EVENT, labTurn()));
    await act(async () => lab.emit(TEAM_EVENT, labTurn()));
    await act(async () => lab.emit(TEAM_EVENT, { nonsense: true }));
    expect(count).toBe(1);
    expect(teamTurnState().unreadable).toBe(1);
    release();
    await waitFor(() => expect(calls("code_team_loop_report")).toHaveLength(1));
  });
});
