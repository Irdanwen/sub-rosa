/**
 * The team's surface reads (lot C7.6, ADR-0132): bindings to the desktop's
 * commands, the closed parsing of what they answer, and the few arithmetic
 * and wording helpers the surface shows.
 *
 * The rule of this file, and of everything under `components/code/team/`:
 * **the surface reads, the orchestrator decides.** Nothing here says which
 * phase comes next, whether a card passed, or what a reply means. It shows
 * the rows as they are, and sends what the person did: start, answer the
 * pilot, resume, replan, stop. A view that cannot be read whole (a word the
 * surface does not know, a field of the wrong type) is not shown in part:
 * `parseTeamView` answers `null`, and the surface says so.
 *
 * Desktop only. The phone reads a run through its mirror and has no
 * orchestrator to ask (`components/mobile/screens/code/TeamQueue.tsx`).
 */

import { t } from "../i18n";
import { modelPrivacyBadge } from "../model-privacy";
import { invoke, listVeniceModels, type VeniceModelDto } from "../tauri";
import events from "./team-events.json";
import {
  formatUsd,
  outcomeLabel,
  parseTeamDigest,
  phaseLabel,
  TEAM_MAX_REPRISES,
  type TeamDigest,
  type TeamDigestTask,
  type TeamPhase,
  type TeamStatus,
} from "./team-digest";

export { formatUsd, outcomeLabel, parseTeamDigest, phaseLabel, TEAM_MAX_REPRISES };
export type { TeamDigest, TeamDigestTask, TeamPhase, TeamStatus };

/** The event a turn is asked of the window on, and the one that says the
 * loop moved without asking. Both names live in `team-events.json`, which
 * the Rust test reads too. */
export const TEAM_EVENT: string = events.turn;
export const TEAM_CHANGED_EVENT: string = events.changed;
const COMMANDS = events.commands;

export type TeamLineState = "intended" | "answered" | "settled" | "lost";

const STATUSES: TeamStatus[] = ["running", "waiting", "stopped", "finished", "failed"];
const PHASES: TeamPhase[] = [
  "interview",
  "mandate",
  "checks",
  "code",
  "control",
  "decision",
  "finish",
];
const STATES: TeamLineState[] = ["intended", "answered", "settled", "lost"];

/** The roles a seat can have, in the order the bar shows them. */
export const TEAM_ROLES = ["lead", "builder", "check_author", "objection", "verdict"] as const;
export type TeamRole = (typeof TEAM_ROLES)[number];

export type TeamTurnRequest = {
  lineId: string;
  mandateId: string;
  taskId: string;
  phase: TeamPhase;
  role: string;
  model: string;
  attempt: number;
  turn: number;
  session: string | null;
  tree: string;
  prompt: string;
  reservedUsd: number;
};

export type TeamTurnReport = {
  lineId: string;
  reply: string | null;
  session: string | null;
  costUsd: number | null;
  inputTokens: number | null;
  outputTokens: number | null;
  error: string | null;
  /** The turn never started (a place taken, a refusal before the call): nothing
   * ran and nothing was billed, and the desktop keeps the turn and hands it
   * again. Absent for a turn that was made. */
  notStarted?: boolean;
};

export type TeamLine = {
  id: string;
  taskId: string;
  phase: TeamPhase;
  attempt: number;
  turn: number;
  role: string;
  state: TeamLineState;
  outcome: string | null;
  reservedUsd: number;
  costUsd: number;
  model: string;
  batch: string;
  /** True only for a line settled `silent` that the loop gave up on without
   * ever starting it. A line that only waits for another try is false: its
   * wait is `waitsFor`. */
  neverStarted: boolean;
};

export type TeamLogEntry = {
  seq: number;
  kind: "question" | "answer";
  author: string;
  text: string;
  answers: number | null;
  createdAt: string;
};

export type TeamCard = {
  id: string;
  position: number;
  request: string;
  title: string;
  objective: string;
  interface: string;
  checkKind: string;
  scope: string[];
  budgetUsd: number;
  spentUsd: number;
  status: string;
  log: TeamLogEntry[];
};

export type TeamSeat = { role: string; model: string };

/** What a running team waits for before its next turn can go (said by the
 * desktop's loop, never asked on a clock). */
export type TeamWait =
  | { kind: "place"; chats: number; team: number }
  | { kind: "start"; why: string }
  | { kind: "refused"; why: string }
  | { kind: "runtime"; why: string };

export type TeamView = {
  mandateId: string;
  status: TeamStatus;
  waiting: string;
  composition: string;
  caps: Record<string, number>;
  spent: Record<string, number>;
  reserved: Record<string, number>;
  maybeBilledUsd: number;
  seats: TeamSeat[];
  lines: TeamLine[];
  cards: TeamCard[];
  /** `null` when the team waits for nothing of the kind. */
  waitsFor: TeamWait | null;
};

export type TeamQuote = {
  perRole: Record<string, number>;
  totalUsd: number;
  repriseUsd: number;
  toMeasure: boolean;
};

export type TeamPreview = {
  quote: TeamQuote;
  budgetUsd: number;
  overBudget: boolean;
  cards: number;
};

export type TeamRosterSeat = {
  slot: string;
  role: string;
  model: string;
  family: string;
  /** The model the team ships this seat on, when the seat runs another one. */
  planned?: string;
  /** Why: the model is no longer served, or still served but no longer declared private. */
  plannedReason?: "not_served" | "not_private";
};
export type TeamRoster = {
  composition: string;
  seats: TeamRosterSeat[];
  reusedFamilies: string[];
};

export type TeamLane = {
  id: string;
  taskId: string;
  role: string;
  phase: TeamPhase;
  state: TeamLineState;
  outcome: string | null;
  reply: string;
  failing: string;
  reasons: string;
  why: string;
  batch: string;
  /** As on a line: a turn given up on, never one that only waits. */
  neverStarted: boolean;
};

// --- Closed parsing ---------------------------------------------------------------

type Rec = Record<string, unknown>;

function rec(value: unknown): Rec | null {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as Rec) : null;
}
const num = (value: unknown): value is number =>
  typeof value === "number" && Number.isFinite(value);
const str = (value: unknown): value is string => typeof value === "string";
function numbers(value: unknown): Record<string, number> | null {
  const map = rec(value);
  if (!map) return null;
  for (const entry of Object.values(map)) if (!num(entry)) return null;
  return map as Record<string, number>;
}

function parseLine(raw: unknown): TeamLine | null {
  const line = rec(raw);
  if (!line) return null;
  const phase = line.phase as TeamPhase;
  const state = line.state as TeamLineState;
  if (
    !str(line.id) ||
    !str(line.taskId) ||
    !PHASES.includes(phase) ||
    !STATES.includes(state) ||
    !num(line.attempt) ||
    !num(line.turn) ||
    !str(line.role) ||
    !(line.outcome === null || str(line.outcome)) ||
    !num(line.reservedUsd) ||
    !num(line.costUsd) ||
    !str(line.model) ||
    !str(line.batch) ||
    typeof line.neverStarted !== "boolean"
  ) {
    return null;
  }
  return line as unknown as TeamLine;
}

function parseCard(raw: unknown): TeamCard | null {
  const card = rec(raw);
  if (!card) return null;
  if (
    !str(card.id) ||
    !num(card.position) ||
    !str(card.request) ||
    !str(card.title) ||
    !str(card.objective) ||
    !str(card.interface) ||
    !str(card.checkKind) ||
    !Array.isArray(card.scope) ||
    !card.scope.every(str) ||
    !num(card.budgetUsd) ||
    !num(card.spentUsd) ||
    !str(card.status) ||
    !Array.isArray(card.log)
  ) {
    return null;
  }
  for (const entry of card.log) {
    const row = rec(entry);
    if (!row || !num(row.seq) || !str(row.text) || !str(row.author)) return null;
    if (row.kind !== "question" && row.kind !== "answer") return null;
  }
  return card as unknown as TeamCard;
}

/** What the team waits for: `null` for nothing (absent counts as nothing),
 * `undefined` for a shape this build cannot read. */
function parseWait(raw: unknown): TeamWait | null | undefined {
  if (raw === undefined || raw === null) return null;
  const wait = rec(raw);
  if (!wait) return undefined;
  if (wait.kind === "place" && num(wait.chats) && num(wait.team)) {
    return { kind: "place", chats: wait.chats, team: wait.team };
  }
  if (wait.kind === "start" && str(wait.why)) return { kind: "start", why: wait.why };
  if (wait.kind === "refused" && str(wait.why)) return { kind: "refused", why: wait.why };
  if (wait.kind === "runtime" && str(wait.why)) return { kind: "runtime", why: wait.why };
  return undefined;
}

/** The loop as the desktop sent it, or `null` when any part of it cannot be
 * read: the surface never shows half a team. */
export function parseTeamView(raw: unknown): TeamView | null {
  const view = rec(raw);
  if (!view) return null;
  const caps = numbers(view.caps);
  const spent = numbers(view.spent);
  const reserved = numbers(view.reserved);
  if (
    !str(view.mandateId) ||
    !STATUSES.includes(view.status as TeamStatus) ||
    !str(view.waiting) ||
    !str(view.composition) ||
    !caps ||
    !spent ||
    !reserved ||
    !num(view.maybeBilledUsd) ||
    !Array.isArray(view.seats) ||
    !Array.isArray(view.lines) ||
    !Array.isArray(view.cards)
  ) {
    return null;
  }
  const seats = view.seats.map(rec);
  if (seats.some((seat) => !seat || !str(seat.role) || !str(seat.model))) return null;
  const lines = view.lines.map(parseLine);
  const cards = view.cards.map(parseCard);
  if (lines.includes(null) || cards.includes(null)) return null;
  const waitsFor = parseWait(view.waitsFor);
  if (waitsFor === undefined) return null;
  return {
    ...(view as unknown as TeamView),
    lines: lines as TeamLine[],
    cards: cards as TeamCard[],
    waitsFor,
  };
}

/** A turn the desktop asks the window to make, or `null` when it is not one. */
export function parseTurnRequest(raw: unknown): TeamTurnRequest | null {
  const turn = rec(raw);
  if (!turn) return null;
  if (
    !str(turn.lineId) ||
    !str(turn.mandateId) ||
    !str(turn.taskId) ||
    !PHASES.includes(turn.phase as TeamPhase) ||
    !str(turn.role) ||
    !str(turn.model) ||
    !num(turn.attempt) ||
    !num(turn.turn) ||
    !(turn.session === null || str(turn.session)) ||
    !str(turn.tree) ||
    !str(turn.prompt) ||
    !num(turn.reservedUsd)
  ) {
    return null;
  }
  return turn as unknown as TeamTurnRequest;
}

function parseQuote(raw: unknown): TeamQuote | null {
  const quote = rec(raw);
  const perRole = numbers(quote?.perRole);
  if (!quote || !perRole || !num(quote.totalUsd) || !num(quote.repriseUsd)) return null;
  return { perRole, totalUsd: quote.totalUsd, repriseUsd: quote.repriseUsd, toMeasure: true };
}

export function parsePreview(raw: unknown): TeamPreview | null {
  const preview = rec(raw);
  const quote = parseQuote(preview?.quote);
  if (!preview || !quote || !num(preview.budgetUsd) || typeof preview.overBudget !== "boolean") {
    return null;
  }
  if (!num(preview.cards)) return null;
  return {
    quote,
    budgetUsd: preview.budgetUsd,
    overBudget: preview.overBudget,
    cards: preview.cards,
  };
}

// --- Bindings ----------------------------------------------------------------------

export async function teamStatus(mandateId: string): Promise<TeamView | null> {
  try {
    return parseTeamView(await invoke<unknown>(COMMANDS.status, { mandateId }));
  } catch (cause) {
    if ((cause as { code?: unknown } | null)?.code === "code_team_loop_missing") return null;
    throw cause;
  }
}

export function teamCards(mandateId: string): Promise<TeamCard[]> {
  return invoke<unknown[]>(COMMANDS.cards, { mandateId }).then((rows) =>
    rows.map(parseCard).filter((card): card is TeamCard => card !== null),
  );
}

export function teamRoster(composition: string): Promise<TeamRoster> {
  return invoke<TeamRoster>(COMMANDS.roster, { composition });
}

export async function teamQuote(
  mandateId: string,
  composition: string,
): Promise<TeamPreview | null> {
  return parsePreview(await invoke<unknown>(COMMANDS.quote, { mandateId, composition }));
}

export function teamCardsCreate(mandateId: string, proposal: string) {
  return invoke<unknown[]>(COMMANDS.cardsCreate, { mandateId, proposal });
}

/** The start. `confirmed` is the person's yes to a quote above the cards'
 * budgets: the desktop refuses without it. */
export function teamStart(mandateId: string, composition: string, confirmed: boolean) {
  return invoke<unknown>(COMMANDS.start, { mandateId, composition, confirmed });
}

export function teamLane(lineId: string): Promise<TeamLane> {
  return invoke<TeamLane>(COMMANDS.lane, { lineId });
}

export type TeamDecision = "resume" | "replan" | "ask" | "stop";

/** The person's gesture on a waiting team. A resume goes through the
 * desktop's checked path (`resume_after_answer`), which refuses a team that
 * is not waiting for this answer. */
export function teamDecide(
  mandateId: string,
  action: TeamDecision,
  taskId?: string,
  text?: string,
) {
  return invoke<string>(COMMANDS.decide, { mandateId, action, taskId, text });
}

/** The person's answer to a question of a card, appended to its log. */
export function teamAnswer(taskId: string, question: number, text: string) {
  return invoke<unknown>(COMMANDS.cardAnswer, { taskId, question, text });
}

export function teamReport(report: TeamTurnReport) {
  return invoke<unknown>(COMMANDS.report, { report });
}

// --- What the surface shows --------------------------------------------------------

/** What the bar says of one role: what it has spent and what it holds back
 * for a call in flight, against its cap. */
export function roleCost(view: TeamView, role: string) {
  return {
    spent: view.spent[role] ?? 0,
    reserved: view.reserved[role] ?? 0,
    cap: view.caps[role] ?? 0,
  };
}

export function totals(view: TeamView) {
  const sum = (map: Record<string, number>) => Object.values(map).reduce((a, b) => a + b, 0);
  return {
    spent: sum(view.spent),
    reserved: sum(view.reserved),
    cap: sum(view.caps),
    maybeBilled: view.maybeBilledUsd,
  };
}

export function roleLabel(role: string): string {
  switch (role) {
    case "lead":
      return t("Pilot");
    case "builder":
      return t("Coder");
    case "check_author":
      return t("Checks");
    case "objection":
      return t("Objection");
    case "verdict":
      return t("Verdict");
    default:
      return t("App");
  }
}

export function compositionLabel(id: string): string {
  if (id === "confidential") return t("Confidential");
  if (id === "power") return t("Power");
  return id;
}

/** The newest line of a card, as the rows give it (written order). */
export function latestLine(view: TeamView, taskId: string): TeamLine | null {
  let found: TeamLine | null = null;
  for (const line of view.lines) if (line.taskId === taskId) found = line;
  return found;
}

export function linesOf(view: TeamView, taskId: string, role?: string): TeamLine[] {
  return view.lines.filter((line) => line.taskId === taskId && (!role || line.role === role));
}

/** The waiting reason as a sentence: `decision:<task>` and `answer:<task>`
 * are the two the desktop writes. Anything else is not guessed at. */
export function waitingFor(view: TeamView): { kind: "decision" | "answer"; taskId: string } | null {
  if (view.status !== "waiting") return null;
  const [kind, ...rest] = view.waiting.split(":");
  const taskId = rest.join(":");
  if ((kind === "decision" || kind === "answer") && taskId) return { kind, taskId };
  return null;
}

/** The question of a card nobody has answered yet. */
export function openQuestion(card: TeamCard): TeamLogEntry | null {
  const questions = card.log.filter((entry) => entry.kind === "question");
  const last = questions[questions.length - 1];
  if (!last) return null;
  const answered = card.log.some((entry) => entry.kind === "answer" && entry.answers === last.seq);
  return answered ? null : last;
}

// --- Privacy, said as the operator says it -------------------------------------------

export type RolePrivacy = { known: boolean; label: string; description: string };

/** What the catalog declares of a model's privacy, in the app's own words
 * (`model-privacy.ts`). A model the catalog does not list, or lists with no
 * policy, is "not stated": the surface never says more than the operator. */
export function privacyOf(model: string, catalog: VeniceModelDto[] | null): RolePrivacy {
  const entry = catalog?.find((candidate) => candidate.id === model);
  const badge = entry ? modelPrivacyBadge(entry) : undefined;
  if (badge) return { known: true, label: badge.label, description: badge.description };
  return {
    known: false,
    label: t("Privacy not stated"),
    description: t("The catalog does not state a privacy policy for this model."),
  };
}

export async function teamModelCatalog(): Promise<VeniceModelDto[] | null> {
  try {
    return (await listVeniceModels("generation")).models;
  } catch {
    return null;
  }
}
