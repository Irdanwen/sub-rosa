/** The code lab's change review (lot C2.2): thirty changed files in memory,
 * each with its hunks, and the commands the review sends. Keeping or
 * reverting a hunk takes it out of its file's diff, as Rust does once the
 * start or the file moved. Data, not copy. */
import type { FileChange } from "../lib/code-mode";
import type { LabHandler } from "./code-lab-bridge";

type LabFile = { path: string; hunks: string[]; added: boolean };

function hunk(start: number, removed: string[], added: string[], context = ["}"]): string {
  const lines = [
    ...removed.map((line) => `-${line}`),
    ...added.map((line) => `+${line}`),
    ...context.map((line) => ` ${line}`),
  ];
  return `@@ -${start},${removed.length + context.length} +${start},${added.length + context.length} @@\n${lines.join("\n")}\n`;
}

function makeFiles(): LabFile[] {
  const files: LabFile[] = [
    {
      path: "src-tauri/src/db/migrations.rs",
      added: false,
      hunks: [
        hunk(
          40,
          ["    conn.execute_batch(FTS_SQL)?;"],
          [
            "    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;",
            '    if !fts_exists(&tx, "notes_fts")? {',
            "        tx.execute_batch(FTS_SQL)?;",
            "    }",
            "    tx.commit()?;",
          ],
        ),
        hunk(
          88,
          ["fn fts_exists(conn: &Connection) -> bool {"],
          ["fn fts_exists(conn: &Connection, name: &str) -> Result<bool> {"],
        ),
      ],
    },
    {
      path: "src-tauri/src/db/mod.rs",
      added: false,
      hunks: [
        hunk(3, ["   pub use rusqlite::Connection;"], ["pub use rusqlite::Connection;"], [""]),
      ],
    },
  ];
  for (let index = 0; index < 28; index += 1) {
    const name = `src/lib/module-${String(index + 1).padStart(2, "0")}.ts`;
    const hunks =
      index % 4 === 0
        ? [
            hunk(12, ["  return value;"], ["    return value;"]),
            hunk(30, [`const limit = ${index};`], [`const limit = ${index + 1};`]),
          ]
        : index % 4 === 1
          ? [
              hunk(
                5,
                ["export function read(path: string) {", "  return fs.readFileSync(path);"],
                [
                  "export async function read(path: string, options: ReadOptions = {}) {",
                  "  const handle = await open(path, options.flags ?? 'r');",
                  "  try {",
                  "    return await handle.readFile({ encoding: options.encoding });",
                  "  } finally {",
                  "    await handle.close();",
                  "  }",
                ],
              ),
            ]
          : [
              hunk(8, [`// TODO ${index}`], [`// Done in lot ${index}`]),
              hunk(20, ["let total = 0;"], ["let total = 1;"]),
            ];
    files.push({ path: name, added: false, hunks });
  }
  return files;
}

export type LabReview = {
  files: LabFile[];
  acted: { path: string; index: number; action: string }[];
  /** How long an action on a part takes, for the journeys that click
   * during one. */
  slowMs: number;
  /** Git repositories that appeared during the run (`&appeared=1`). */
  appeared: { path: string; identity: string }[];
  kept: string[];
};

export function createLabReview(): LabReview {
  return { files: makeFiles(), acted: [], slowMs: 0, appeared: [], kept: [] };
}

function change(file: LabFile): FileChange {
  const diff = `--- a/${file.path}\n+++ b/${file.path}\n${file.hunks.join("")}`;
  let additions = 0;
  let deletions = 0;
  for (const line of diff.split("\n")) {
    if (line.startsWith("+++") || line.startsWith("---")) continue;
    if (line.startsWith("+")) additions += 1;
    else if (line.startsWith("-")) deletions += 1;
  }
  return {
    path: file.path,
    status: file.added ? "added" : "modified",
    diff,
    additions,
    deletions,
    binary: false,
    revertible: true,
    truncated: false,
  };
}

export function reviewHandlers(state: LabReview, folder: string): Record<string, LabHandler> {
  return {
    code_review_changes: () => ({
      status: { active: true, folder, base: "git", startedAt: "2026-11-14T09:00:00Z" },
      changes: state.files.filter((file) => file.hunks.length > 0).map(change),
      truncated: false,
      appearedRepositories: state.appeared,
      repositoriesUnchecked: false,
    }),
    code_review_keep_repository: ({ request }) => {
      const { path, identity, confirmed } = request as {
        path: string;
        identity: string;
        confirmed?: boolean;
      };
      if (!confirmed) {
        throw {
          code: "code_review_repository_unconfirmed",
          message: "Confirm that you keep this repository.",
        };
      }
      if (!state.appeared.some((item) => item.path === path && item.identity === identity)) {
        throw {
          code: "code_review_repository_unknown",
          message: "This repository is no longer one to review. Refresh the review.",
        };
      }
      state.appeared = state.appeared.filter((item) => item.path !== path);
      state.kept.push(path);
      return null;
    },
    code_review_hunk: async ({ request }) => {
      if (state.slowMs > 0) await new Promise((done) => setTimeout(done, state.slowMs));
      const { path, hunk, action } = request as {
        path: string;
        hunk: { index: number; text: string };
        action: string;
      };
      const file = state.files.find((item) => item.path === path);
      const found = file?.hunks[hunk.index];
      if (!file || found?.replace(/\n+$/, "") !== hunk.text.replace(/\n+$/, "")) {
        throw {
          code: "code_review_hunk_moved",
          message: "This part of the change is no longer the one you read. Refresh the review.",
        };
      }
      file.hunks.splice(hunk.index, 1);
      state.acted.push({ path, index: hunk.index, action });
      return null;
    },
    code_review_keep: ({ request }) => {
      const file = state.files.find((item) => item.path === (request as { path: string }).path);
      if (file) file.hunks = [];
      return null;
    },
    code_review_revert: ({ request }) => {
      const file = state.files.find((item) => item.path === (request as { path: string }).path);
      if (file) file.hunks = [];
      return null;
    },
    code_review_stop: () => null,
  };
}
