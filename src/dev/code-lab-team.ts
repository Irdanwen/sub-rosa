/**
 * The team lab's data (lot C7.6): a loop as the desktop's rows say it, in
 * every state the surface shows, and the handlers of the fake bridge that
 * serve it. The vitest suites mount the real components on this, and the
 * screenshots do the same in `code-lab.html?surface=team`. Not shipped.
 */
import type { CouncilVerdict } from "../lib/council";
import type { TeamCard, TeamLine, TeamPhase, TeamTurnRequest, TeamView } from "../lib/code/team";
import type { LabHandler } from "./code-lab-bridge";

export const TEAM_MANDATE = "mandate-lab";

const REQUEST =
  "Add a /v1/messages pass-through so Claude Code runs on Carpe Diem, with the same counting as the sidecar.";

const SEATS = [
  { role: "lead", model: "zai-org-glm-5-2" },
  { role: "builder", model: "kimi-k2-7-code" },
  { role: "check_author", model: "grok-build-0-1" },
  { role: "objection", model: "deepseek-v4-pro" },
  { role: "verdict", model: "deepseek-v4-pro" },
  { role: "verdict", model: "grok-build-0-1" },
  { role: "verdict", model: "zai-org-glm-5-2" },
];

function card(
  position: number,
  title: string,
  kind: string,
  status: string,
  spent: number,
): TeamCard {
  return {
    id: `task-${position + 1}`,
    position,
    request: REQUEST,
    title,
    objective: `Do ${title.toLowerCase()} and keep the sidecar's counting.`,
    interface: "fn handle(req: Request) -> Response",
    checkKind: kind,
    scope: ["src-tauri/src/passthrough.rs"],
    budgetUsd: 0.6,
    spentUsd: spent,
    status,
    log: [],
  };
}

let counter = 0;
function line(
  taskId: string,
  phase: TeamPhase,
  role: string,
  state: TeamLine["state"],
  outcome: string | null,
  extra: Partial<TeamLine> = {},
): TeamLine {
  counter += 1;
  return {
    id: `line-${counter}`,
    taskId,
    phase,
    attempt: 0,
    turn: 0,
    role,
    state,
    outcome,
    reservedUsd: 0.1,
    costUsd: state === "intended" ? 0 : 0.06,
    model: "",
    batch: "",
    neverStarted: false,
    ...extra,
  };
}

function settledTask(id: string): TeamLine[] {
  return [
    line(id, "checks", "check_author", "settled", "adopted", {
      model: "grok-build-0-1",
      batch: "4be1c09a77d2e5f1aa90",
    }),
    line(id, "code", "builder", "settled", "handoff", { model: "kimi-k2-7-code" }),
    line(id, "control", "app", "settled", "green"),
    line(id, "control", "verdict", "settled", "held", { turn: 1 }),
    line(id, "decision", "app", "settled", "done"),
  ];
}

export type TeamScenario = "working" | "decision" | "answer" | "lost" | "finished";

/** A loop mid-work: two tasks done, the third on its first reprise. */
export function labTeamView(scenario: TeamScenario = "working"): TeamView {
  counter = 0;
  const cards = [
    card(0, "Route /v1/messages", "red_green", "done", 0.31),
    card(1, "Count message_delta", "red_green", "done", 0.28),
    card(2, "Caps and low balance", "red_green", "building", 0.4),
    card(3, "Egress journal", "green_green", "pending", 0),
    card(4, "Proxy cleanup", "green_green", "pending", 0),
  ];
  const lines: TeamLine[] = [...settledTask("task-1"), ...settledTask("task-2")];
  const third: TeamLine[] = [
    line("task-3", "checks", "check_author", "settled", "adopted", {
      model: "grok-build-0-1",
      batch: "4be1c09a77d2e5f1aa90",
    }),
    line("task-3", "code", "builder", "settled", "handoff", { model: "kimi-k2-7-code" }),
    line("task-3", "control", "app", "settled", "red"),
    line("task-3", "decision", "app", "settled", "retry"),
    line("task-3", "code", "builder", "intended", null, {
      attempt: 1,
      model: "kimi-k2-7-code",
      reservedUsd: 0.12,
    }),
  ];
  lines.push(...third);
  let status: TeamView["status"] = "running";
  let waiting = "";
  let maybeBilled = 0;
  if (scenario === "decision") {
    third[4] = line("task-3", "code", "builder", "settled", "handoff", { attempt: 2 });
    third.push(
      line("task-3", "control", "app", "settled", "red", { attempt: 2 }),
      line("task-3", "decision", "app", "settled", "pilot", { attempt: 2 }),
    );
    lines.splice(lines.length - 5, 5, ...third);
    cards[2].status = "paused";
    status = "waiting";
    waiting = "decision:task-3";
  }
  if (scenario === "answer") {
    cards[2].status = "paused";
    cards[2].log = [
      {
        seq: 1,
        kind: "question",
        author: "lead",
        text: "Should a low balance cut a stream that already started, or only refuse the next request?",
        answers: null,
        createdAt: "2026-11-30T10:00:00Z",
      },
    ];
    status = "waiting";
    waiting = "answer:task-3";
  }
  if (scenario === "lost") {
    lines.push(
      line("task-3", "code", "builder", "lost", "lost", { attempt: 1, reservedUsd: 0.24 }),
    );
    maybeBilled = 0.24;
  }
  if (scenario === "finished") {
    for (const entry of cards) entry.status = "done";
    for (const id of ["task-3", "task-4", "task-5"]) lines.push(...settledTask(id));
    status = "finished";
  }
  const spent: Record<string, number> = {
    lead: 0.21,
    builder: 0.64,
    check_author: 0.07,
    objection: 0.05,
    verdict: 0.07,
  };
  return {
    mandateId: TEAM_MANDATE,
    status,
    waiting,
    composition: "confidential",
    caps: { lead: 0.3, builder: 2.25, check_author: 0.15, objection: 0.09, verdict: 0.21 },
    spent,
    reserved: {
      lead: 0,
      builder: scenario === "working" ? 0.12 : 0,
      check_author: 0,
      objection: 0,
      verdict: 0,
    },
    maybeBilledUsd: maybeBilled,
    seats: SEATS,
    lines,
    cards,
    waitsFor: null,
  };
}

export function labVerdict(): CouncilVerdict[] {
  const at = "2026-11-30T10:05:00Z";
  return [
    {
      mandateId: TEAM_MANDATE,
      round: 1,
      status: "ready",
      criteria: [
        {
          statement: "A reached cap refuses the next request",
          status: "satisfied",
          evidence: "passthrough_caps.rs:41, cap_blocks_new_request passes",
          seat: "conformance",
        },
        {
          statement: "A low balance cuts the stream in progress",
          status: "unsatisfied",
          evidence:
            "caps::low_balance_stops_stream fails: stream.is_closed() (passthrough_caps.rs:41)",
          seat: "conformance",
        },
        {
          statement: "The error message matches the sidecar's",
          status: "satisfied",
          evidence: "diff l. 88 to 102, handoff note point 2",
          seat: "letter",
        },
      ],
      findings: [
        {
          kind: "collateral",
          summary: "The coder changed egress.rs without being asked",
          evidence: "diff, egress.rs l. 12 to 30",
          seat: "collateral",
        },
      ],
      promptVersion: "lab",
      createdAt: at,
      updatedAt: at,
    },
  ];
}

export function labTurn(): TeamTurnRequest {
  return {
    lineId: "line-turn-1",
    mandateId: TEAM_MANDATE,
    taskId: "task-3",
    phase: "code",
    role: "builder",
    model: "kimi-k2-7-code",
    attempt: 1,
    turn: 0,
    session: null,
    tree: "/work/acme",
    prompt: "Brief.\n\nTask 3.",
    reservedUsd: 0.12,
  };
}

export const LAB_QUOTE = {
  quote: {
    perRole: { lead: 0.21, builder: 1.4, check_author: 0.1, objection: 0.07, verdict: 0.16 },
    totalUsd: 1.94,
    repriseUsd: 0.48,
    toMeasure: true,
  },
  budgetUsd: 3,
  overBudget: false,
  cards: 5,
};

export const LAB_CATALOG = {
  mode: "generation",
  modelType: "text",
  selectedModel: "",
  models: [
    {
      provider: "x",
      id: "kimi-k2-7-code",
      name: "Kimi",
      modelType: "text",
      privacy: "private",
      traits: [],
      capabilities: [],
    },
    {
      provider: "x",
      id: "zai-org-glm-5-2",
      name: "GLM",
      modelType: "text",
      privacy: "e2ee",
      traits: [],
      capabilities: [],
    },
    {
      provider: "x",
      id: "grok-build-0-1",
      name: "Grok",
      modelType: "text",
      privacy: "private",
      traits: [],
      capabilities: [],
    },
    {
      provider: "x",
      id: "deepseek-v4-pro",
      name: "DeepSeek",
      modelType: "text",
      traits: [],
      capabilities: [],
    },
  ],
};

/** The bridge's handlers for a team: the view is read from `state.view`. */
export function teamHandlers(state: {
  view: TeamView | null;
  quote?: typeof LAB_QUOTE;
  ready?: boolean;
  /** Seats the roster says another model stands in for: slot to the planned model. */
  planned?: Record<string, string>;
  /** Why a planned seat stands down (slot to `not_served` or `not_private`). */
  plannedReason?: Record<string, string>;
}): Record<string, LabHandler> {
  const lane = (args: Record<string, unknown>) => {
    const found = state.view?.lines.find((entry) => entry.id === args.lineId);
    return {
      id: args.lineId,
      taskId: found?.taskId ?? "",
      role: found?.role ?? "builder",
      phase: found?.phase ?? "code",
      state: found?.state ?? "settled",
      outcome: found?.outcome ?? null,
      reply:
        "Handoff: added the route and the counting.\n<img src=x onerror=alert(1)> [open](https://example.com/phish)",
      failing:
        "test caps::low_balance_stops_stream ... FAILED\n  assertion failed: stream.is_closed()",
      reasons: "",
      why: "",
      batch: found?.batch ?? "",
      neverStarted: found?.neverStarted ?? false,
    };
  };
  return {
    code_team_loop_status: () => {
      if (!state.view) {
        const error = new Error("This mandate has no loop.") as Error & { code?: string };
        error.code = "code_team_loop_missing";
        throw error;
      }
      return state.view;
    },
    code_team_cards: () => (state.view ? state.view.cards : labTeamView().cards),
    code_team_roster: (args) => ({
      composition: args.composition,
      seats: SEATS.map((seat, index) => {
        const slot = `${seat.role}_${index}`;
        const planned = state.planned?.[slot];
        const plannedReason = state.plannedReason?.[slot];
        return {
          slot,
          ...seat,
          family: "x",
          ...(planned ? { planned, plannedReason: plannedReason ?? "not_served" } : {}),
        };
      }),
      reusedFamilies: [],
    }),
    code_team_loop_quote: () => state.quote ?? LAB_QUOTE,
    code_team_loop_lane: lane,
    list_venice_models: () => LAB_CATALOG,
    council_verdicts: () => labVerdict(),
    council_cycle_for_session: () => ({ id: TEAM_MANDATE }),
    code_team_loop_start: () => LAB_QUOTE.quote,
    code_team_loop_report: () => null,
    code_team_loop_listen: () => null,
    code_team_turn_ready: () => state.ready ?? false,
    code_team_turn: () => ({
      reply: "Done.",
      session: "run-1",
      costUsd: 0.2,
      inputTokens: 10,
      outputTokens: 5,
      error: null,
    }),
    code_team_loop_decide: () => "Waiting",
    code_team_card_answer: () => ({}),
    code_team_cards_create: () => [],
  };
}

/** The digest a run mirror carries for the team of `labTeamView`. */
export function labTeamDigest(scenario: TeamScenario = "working") {
  const view = labTeamView(scenario);
  const waiting = view.waiting.split(":")[0];
  const ask = scenario === "answer" ? view.cards[2].log[0] : undefined;
  return {
    v: 1,
    status: view.status,
    waiting: waiting === "decision" || waiting === "answer" ? waiting : "",
    composition: view.composition,
    spent: 1.04,
    cap: 3,
    maybe: view.maybeBilledUsd,
    tasks: view.cards.map((card) => {
      const lines = view.lines.filter((line) => line.taskId === card.id);
      const last = lines[lines.length - 1];
      return {
        n: card.position + 1,
        title: card.title,
        kind: card.checkKind,
        status: card.status,
        phase: last?.phase ?? "",
        outcome: last?.neverStarted ? "unstarted" : (last?.outcome ?? null),
        retry: Math.max(0, ...lines.map((line) => line.attempt)),
        spent: card.spentUsd,
        budget: card.budgetUsd,
      };
    }),
    ask: ask ? { n: 3, q: ask.seq, text: ask.text } : null,
  };
}
