/** Scratch harness: mounts the Code mode surfaces (lots C2.1 to C2.3) on
 * their own, with a fake Tauri bridge and a folder in memory, for the
 * Playwright journeys under `e2e/code/` and for screenshots. Not shipped:
 * `code-lab.html` is not a build input.
 *
 * `?surface=tools|review|rail` picks the surface, `&theme=dark` the theme. */
import { createRoot } from "react-dom/client";
import { AgentToolPartRow } from "../components/agent/AgentToolRow";
import { setActiveCodeFolder } from "../lib/code/tool-rows";
import "../styles/app.css";
import { installLabBridge } from "./code-lab-bridge";
import { LAB_FILES, LAB_FOLDER, LAB_TOOL_PARTS } from "./code-lab-tools";

const params = new URLSearchParams(window.location.search);
document.documentElement.dataset.theme = params.get("theme") === "dark" ? "dark" : "light";

installLabBridge({
  hermes_bridge_file_text: ({ request }) => LAB_FILES[(request as { path: string }).path] ?? null,
});
setActiveCodeFolder(LAB_FOLDER);

function ToolsSurface() {
  return (
    <main className="code-lab" data-surface="tools">
      {LAB_TOOL_PARTS.map((part) => (
        <AgentToolPartRow key={part.id} part={part} />
      ))}
    </main>
  );
}

const root = document.getElementById("root");
if (root) createRoot(root).render(<ToolsSurface />);
