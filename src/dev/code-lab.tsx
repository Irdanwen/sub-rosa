/** Scratch harness: mounts the Code mode surfaces (lots C2.1 to C2.3) on
 * their own, with a fake Tauri bridge and a folder in memory, for the
 * Playwright journeys under `e2e/code/` and for screenshots. Not shipped:
 * `code-lab.html` is not a build input.
 *
 * `?surface=tools|review|rail` picks the surface, `&theme=dark` the theme. */
import { createRoot } from "react-dom/client";
import { AgentToolPartRow } from "../components/agent/AgentToolRow";
import { CodeReviewPanel } from "../components/agent/CodeReviewPanel";
import { StepRail } from "../components/code/timeline/StepRail";
import { Dialog } from "../components/ui/Dialog";
import { rememberChatSeams } from "../lib/code/chat-seams";
import { setActiveCodeFolder } from "../lib/code/tool-rows";
import "../styles/app.css";
import "../styles/code-review.css";
import { installLabBridge } from "./code-lab-bridge";
import { createLabRail, railHandlers, railSeams } from "./code-lab-rail";
import { createLabReview, reviewHandlers } from "./code-lab-review";
import { LAB_FILES, LAB_FOLDER, LAB_TOOL_PARTS } from "./code-lab-tools";

const params = new URLSearchParams(window.location.search);
const surface = params.get("surface") ?? "tools";
document.documentElement.dataset.theme = params.get("theme") === "dark" ? "dark" : "light";

const review = createLabReview();
const rail = createLabRail();
const sent: { sessionId: string; text: string }[] = [];
const lab = installLabBridge({
  hermes_bridge_file_text: ({ request }) => LAB_FILES[(request as { path: string }).path] ?? null,
  ...reviewHandlers(review, LAB_FOLDER),
  ...railHandlers(rail),
});
Object.assign(lab, { review, rail, sent });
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

const SURFACES: Record<string, () => JSX.Element> = {
  tools: ToolsSurface,
  review: ReviewSurface,
  rail: RailSurface,
};
const Surface = SURFACES[surface] ?? ToolsSurface;
const root = document.getElementById("root");
if (root) createRoot(root).render(<Surface />);
