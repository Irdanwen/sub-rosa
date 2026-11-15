/** The code lab's session bar and dock (lots C2.4 to C2.7): Code mode on
 * in a chat, its mode and budget, the person's terminal (an echo), the
 * folder's files, the plan, and the editors found. Data, not copy. */
import type { LabHandler } from "./code-lab-bridge";

export type LabSession = {
  mode: "plan" | "build";
  typed: string[];
  opened: { path: string; line: number; editor: string }[];
  saved: { path: string; content: string }[];
  terminals: number;
  closed: number;
  files: Record<string, string>;
};

const FOLDER = "/work/sub-rosa";
const PLAN = `${FOLDER}/.subrosa/plan.md`;

/** A stand-in for the plan's sha-256: any change of the text changes it. */
function printOf(text: string): string {
  let hash = 5381;
  for (let index = 0; index < text.length; index += 1) {
    hash = ((hash * 33) ^ text.charCodeAt(index)) >>> 0;
  }
  return `${hash.toString(16)}-${text.length}`;
}

export function createLabSession(files: Record<string, string>): LabSession {
  return {
    mode: "build",
    typed: [],
    opened: [],
    saved: [],
    terminals: 0,
    closed: 0,
    files: {
      ...files,
      [`${FOLDER}/.subrosa/plan.md`]:
        "1. Read run_migrations and the creation of notes_fts\n2. Reproduce under load (8 concurrent starts)\n3. Take a lock around the creation of the virtual tables\n4. Run the db suite and the test 50 times\n",
      [`${FOLDER}/README.md`]: "# Sub Rosa\n\nA private place for your notes.\n",
    },
  };
}

type LabEntry = { name: string; path: string; kind: string; children: LabEntry[] | null };

function entry(path: string, children?: LabEntry[]): LabEntry {
  return {
    name: path.split("/").pop() ?? path,
    path: `${FOLDER}/${path}`,
    kind: children ? "directory" : "file",
    children: children ?? null,
  };
}

export function sessionHandlers(
  state: LabSession,
  send: (channel: unknown, message: unknown) => void,
  trusted: boolean,
): Record<string, LabHandler> {
  const channels = new Map<string, unknown>();
  const encode = (text: string) => btoa(String.fromCharCode(...new TextEncoder().encode(text)));
  return {
    code_review_status: () => ({
      active: true,
      folder: FOLDER,
      base: "git",
      startedAt: "2026-11-14T09:00:00Z",
    }),
    code_run_guard: () => ({
      runId: "run-1",
      budgetUsd: 2,
      spentUsd: 0.42,
      reached: false,
      metering: "measured",
      defaultBudgetUsd: 2,
      recent: [],
    }),
    code_run_mode: () => ({
      runId: "run-1",
      mode: state.mode,
      planPath: `${FOLDER}/.subrosa/plan.md`,
    }),
    code_run_set_mode: ({ request }) => {
      const mode = (request as { mode: string }).mode;
      if (mode === "auto") {
        throw {
          code: "code_mode_auto_unavailable",
          message:
            "Auto needs an action judge and the egress proxy, which are not in this version.",
        };
      }
      state.mode = mode === "plan" ? "plan" : "build";
      return { runId: "run-1", mode: state.mode, planPath: `${FOLDER}/.subrosa/plan.md` };
    },
    code_plan_read: () => {
      const text = state.files[PLAN];
      return text == null ? { text: null, print: null } : { text, print: printOf(text) };
    },
    code_plan_approve: ({ request }) => {
      const text = state.files[PLAN];
      if (text == null) {
        throw { code: "code_plan_missing", message: "There is no plan to approve yet." };
      }
      if ((request as { print?: string }).print !== printOf(text)) {
        throw {
          code: "code_plan_changed",
          message: "The plan changed since you read it. Read the new one, then approve it.",
        };
      }
      state.mode = "build";
      return { mode: { runId: "run-1", mode: "build", planPath: PLAN }, text };
    },
    code_terminal_open: ({ onOutput }) => {
      if (!trusted) {
        throw {
          code: "code_terminal_untrusted",
          message: "The terminal opens once you trust this project.",
        };
      }
      state.terminals += 1;
      const id = `term-${state.terminals}`;
      channels.set(id, onOutput);
      setTimeout(() => send(onOutput, { id, data: encode("sub-rosa % ") }), 30);
      return { id, shell: "/bin/zsh" };
    },
    code_terminal_write: ({ request }) => {
      const { id, data } = request as { id: string; data: string };
      state.typed.push(data);
      const echo = data === "\r" ? "\r\nsub-rosa % " : data;
      send(channels.get(id), { id, data: encode(echo) });
      return null;
    },
    code_terminal_resize: () => null,
    code_terminal_close: () => {
      state.closed += 1;
      return null;
    },
    hermes_bridge_filesystem_snapshot: () => ({
      roots: [
        {
          id: "working-dir-1",
          label: "Working folder",
          path: FOLDER,
          description: "",
          entries: [
            entry(".git", []),
            entry("src-tauri", [
              entry("src-tauri/src", [
                entry("src-tauri/src/db", [
                  entry("src-tauri/src/db/migrations.rs"),
                  entry("src-tauri/src/db/fts.rs"),
                ]),
              ]),
            ]),
            entry("README.md"),
          ],
        },
      ],
    }),
    code_editors: () => [
      { id: "vscode", name: "VS Code" },
      { id: "zed", name: "Zed" },
    ],
    code_open_in_editor: ({ request }) => {
      state.opened.push(request as LabSession["opened"][number]);
      return null;
    },
    code_file_save: ({ request }) => {
      const { path, expected, content } = request as {
        path: string;
        expected: string;
        content: string;
      };
      const absolute = `${FOLDER}/${path}`;
      if (state.files[absolute] !== expected) {
        throw {
          code: "code_file_changed",
          message: "This file changed since you opened it. Open it again to edit the new version.",
        };
      }
      state.files[absolute] = content;
      state.saved.push({ path, content });
      return null;
    },
  };
}
