/** Scratch harness: mounts the Code mode surfaces (lots C2.1 to C2.3) on
 * their own, with a fake Tauri bridge and a folder in memory, for the
 * Playwright journeys under `e2e/code/` and for screenshots. Not shipped:
 * `code-lab.html` is not a build input.
 *
 * `?surface=tools|review|rail|session` picks the surface, `&theme=dark` the
 * theme. */
import { createRoot } from "react-dom/client";
import { AgentToolPartRow } from "../components/agent/AgentToolRow";
import { CodeModeControls } from "../components/agent/CodeModeControls";
import { CodeReviewPanel } from "../components/agent/CodeReviewPanel";
import { StepRail } from "../components/code/timeline/StepRail";
import { Dialog } from "../components/ui/Dialog";
import { rememberChatSeams } from "../lib/code/chat-seams";
import { setActiveCodeFolder } from "../lib/code/tool-rows";
import { useContextualCommands } from "../lib/contextual-commands";
import "../styles/app.css";
import "../styles/code-review.css";
import { installLabBridge } from "./code-lab-bridge";
import { createLabRail, railHandlers, railSeams } from "./code-lab-rail";
import { createLabReview, reviewHandlers } from "./code-lab-review";
import { createLabSession, sessionHandlers } from "./code-lab-session";
import { LAB_FILES, LAB_FOLDER, LAB_TOOL_PARTS } from "./code-lab-tools";
import {
  labTeamDigest,
  labTeamView,
  type TeamScenario,
  TEAM_MANDATE,
  teamHandlers,
} from "./code-lab-team";
import { TeamPhone } from "../components/mobile/screens/code/TeamPhone";
import { TeamSurface } from "../components/code/team/TeamSurface";
import { registerTeamTurnExecutor } from "../lib/code/team-turns";

const params = new URLSearchParams(window.location.search);
const surface = params.get("surface") ?? "tools";
document.documentElement.dataset.theme = params.get("theme") === "dark" ? "dark" : "light";

const review = createLabReview();
if (params.get("appeared") === "1") {
  review.appeared = [
    { path: "vendor/nested/.git", identity: "a1" },
    { path: "docs", identity: "b2" },
  ];
}
const rail = createLabRail();
const session = createLabSession(LAB_FILES);
const approved: string[] = [];
const sent: { sessionId: string; text: string }[] = [];
const send = (channel: unknown, message: unknown) => window.__codeLab?.send(channel, message);
// `?surface=team&scenario=working|decision|answer|lost|finished|start`.
const scenario = params.get("scenario") ?? "working";
const teamState = {
  view: scenario === "start" ? null : labTeamView(scenario as TeamScenario),
};
registerTeamTurnExecutor(async () => ({
  reply: null,
  session: null,
  costUsd: null,
  inputTokens: null,
  outputTokens: null,
}));
const lab = installLabBridge({
  ...teamHandlers(teamState),
  // `&trust=0`: a project the person has not trusted (no terminal).
  ...sessionHandlers(session, send, params.get("trust") !== "0"),
  hermes_bridge_file_text: ({ request }) =>
    session.files[(request as { path: string }).path] ?? null,
  ...reviewHandlers(review, LAB_FOLDER),
  ...railHandlers(rail),
});
Object.assign(lab, { review, rail, sent, session, approved });
setActiveCodeFolder(LAB_FOLDER);
// The chat's seams, as the workspace hands them over: a send is recorded.
rememberChatSeams(railSeams(rail, sent));

function ToolsSurface() {
  return (
    <main className="code-lab" data-surface="tools">
      {LAB_TOOL_PARTS.map((part) => (
        <AgentToolPartRow key={part.id} part={part} />
      ))}
    </main>
  );
}

function ReviewSurface() {
  return (
    <main className="code-lab" data-surface="review">
      <CodeReviewPanel sessionId="lab-session" folder={LAB_FOLDER} onClose={() => undefined} />
    </main>
  );
}

function RailSurface() {
  return (
    <main className="code-lab" data-surface="rail">
      <Dialog
        open
        onClose={() => undefined}
        width="min(760px, calc(100vw - 48px))"
        title="Steps of this run"
      >
        <StepRail sessionId="lab-session" />
      </Dialog>
    </main>
  );
}

/** The palette's commands of this screen, as the ⌘K palette lists them. */
function PaletteCommands() {
  const commands = useContextualCommands();
  return (
    <ul className="code-lab-palette" aria-label="Palette">
      {commands.map((command) => (
        <li key={command.id}>
          <button type="button" onClick={command.run}>
            {command.label}
          </button>{" "}
          <kbd>{command.shortcut}</kbd>
        </li>
      ))}
    </ul>
  );
}

function SessionSurface() {
  return (
    <main className="code-lab" data-surface="session">
      <div className="agent-session-bar code-lab-bar">
        <CodeModeControls sessionId="lab-session" workingDir={LAB_FOLDER} />
      </div>
      <article className="agent-approval-card">
        <div className="agent-approval-actions">
          <button type="button" className="btn btn-secondary" onClick={() => approved.push("once")}>
            Approve once
          </button>
        </div>
      </article>
      <PaletteCommands />
      {/* The chat's composer, where the workspace pins it (M-2). */}
      <div className="agent-workspace">
        <div className="agent-composer">
          <textarea className="agent-composer-box code-lab-composer" aria-label="Message" />
        </div>
      </div>
    </main>
  );
}

function TeamLab() {
  return (
    <main className="code-lab" data-surface="team">
      <TeamSurface mandateId={TEAM_MANDATE} />
    </main>
  );
}

function TeamPhoneLab() {
  return (
    <main className="code-lab" data-surface="teamphone">
      <TeamPhone
        team={labTeamDigest(scenario as TeamScenario)}
        onAnswer={async () => {}}
        answerState={params.get("state")}
      />
    </main>
  );
}

const SURFACES: Record<string, () => JSX.Element> = {
  team: TeamLab,
  teamphone: TeamPhoneLab,
  session: SessionSurface,
  tools: ToolsSurface,
  review: ReviewSurface,
  rail: RailSurface,
};
const Surface = SURFACES[surface] ?? ToolsSurface;
const root = document.getElementById("root");
if (root) createRoot(root).render(<Surface />);
