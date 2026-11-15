/** The code lab's tool rows (lot C2.1): one call of each kind, as the chat
 * keeps them, stored or live. Data, not copy. */
import type { AgentChatToolPart } from "../lib/agent-chat-runtime";

export const LAB_FOLDER = "/work/sub-rosa";

export const LAB_FILES: Record<string, string> = {
  "/work/sub-rosa/src-tauri/src/db/migrations.rs": Array.from({ length: 160 }, (_, index) =>
    index === 41
      ? "    conn.execute_batch(FTS_SQL)?;"
      : index === 7
        ? 'const FTS_SQL: &str = "CREATE VIRTUAL TABLE notes_fts USING fts5(body)";'
        : `// line ${index + 1}`,
  ).join("\n"),
  "/work/sub-rosa/src-tauri/src/db/fts.rs":
    'use rusqlite::Connection;\n\npub fn create(conn: &Connection) {\n    conn.execute_batch("CREATE VIRTUAL TABLE notes_fts USING fts5(body)").ok();\n}\n',
};

const TEST_OUTPUT = [
  "\u001b[32m   Compiling\u001b[0m os-june v1.97.0",
  "running 23 tests",
  "test db::migrations::migrations_tolerate_concurrent_startup ... \u001b[32mok\u001b[0m",
  "test db::migrations::ledger_skips_applied ... \u001b[32mok\u001b[0m",
  ...Array.from({ length: 21 }, (_, index) => `test db::migrations::case_${index} ... ok`),
  "",
  "test result: \u001b[32mok\u001b[0m. 23 passed; 0 failed",
].join("\n");

export const LAB_TOOL_PARTS: AgentChatToolPart[] = [
  {
    type: "tool",
    id: "call_read",
    name: "Read a file",
    text: "",
    status: "complete",
    raw: {
      tool: "read_file",
      args: { path: "src-tauri/src/db/migrations.rs", offset: 1, limit: 140 },
      result: "…",
    },
  },
  {
    type: "tool",
    id: "call_search",
    name: "Searched files",
    text: "",
    status: "complete",
    raw: {
      tool: "search_files",
      args: { pattern: "CREATE VIRTUAL TABLE $T USING fts5" },
      result:
        'src-tauri/src/db/migrations.rs:8:const FTS_SQL: &str = "CREATE VIRTUAL TABLE notes_fts USING fts5(body)";\nsrc-tauri/src/db/fts.rs:4:    conn.execute_batch("CREATE VIRTUAL TABLE notes_fts USING fts5(body)").ok();',
    },
  },
  {
    type: "tool",
    id: "call_patch",
    name: "Edited a file",
    text: "",
    status: "complete",
    raw: {
      tool: "patch",
      args: { path: "src-tauri/src/db/migrations.rs" },
      result: {
        success: true,
        strategy: "exact",
        formatter: "rustfmt",
        diff: [
          "--- a/src-tauri/src/db/migrations.rs",
          "+++ b/src-tauri/src/db/migrations.rs",
          "@@ -40,5 +40,11 @@ fn create_fts_tables(conn) {",
          " fn create_fts_tables(conn: &mut Connection) -> Result<()> {",
          "-    conn.execute_batch(FTS_SQL)?;",
          "+    let tx = conn.transaction_with_behavior(",
          "+        TransactionBehavior::Immediate)?;",
          '+    if !fts_exists(&tx, "notes_fts")? {',
          "+        tx.execute_batch(FTS_SQL)?;",
          "+    }",
          "+    tx.commit()?;",
          "     Ok(())",
          " }",
          "",
        ].join("\n"),
      },
    },
  },
  {
    type: "tool",
    id: "call_patch_fuzzy",
    name: "Edited a file",
    text: "",
    status: "complete",
    raw: {
      tool: "patch",
      args: { path: "src-tauri/src/db/mod.rs" },
      result: {
        success: true,
        strategy: "whitespace_normalized",
        formatter: "rustfmt",
        diff: "--- a/src-tauri/src/db/mod.rs\n+++ b/src-tauri/src/db/mod.rs\n@@ -3,0 +4,2 @@\n+use rusqlite::TransactionBehavior;\n+\n",
        lsp_diagnostics:
          '<diagnostics file="src-tauri/src/db/mod.rs">\nWARNING [4:5] unused import: `TransactionBehavior` (clippy)\n</diagnostics>',
      },
    },
  },
  {
    type: "tool",
    id: "call_terminal",
    name: "Ran a command",
    text: "",
    status: "complete",
    raw: {
      tool: "terminal",
      args: { command: "cargo test -p os-june db::migrations -- --test-threads 8" },
      result: { output: TEST_OUTPUT, exit_code: 0 },
    },
  },
  {
    type: "tool",
    id: "call_terminal_failed",
    name: "Ran a command",
    text: "",
    status: "failed",
    raw: {
      tool: "terminal",
      args: { command: "pnpm typecheck" },
      result: {
        output: "src/a.ts(3,7): error TS2322: Type 'string' is not assignable to type 'number'.",
        exit_code: 2,
      },
    },
  },
];
