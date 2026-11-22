# Sub Rosa in your editor (`subrosa-code acp`)

`subrosa-code acp` makes Sub Rosa an agent that an editor starts. The editor
speaks the Agent Client Protocol (ACP, JSON-RPC on stdio) to it, and Sub
Rosa answers with its own agent: Carpe Diem's inference in a TEE on the `/v1`
rail, Sub Rosa's soul, its code rules, the run's jail and its network filter.
The decision is [ADR-0142](../adr/0142-an-editor-session-is-a-process-of-its-own.md);
the command line is [code-cli.md](../code-cli.md).

## How it works

- **One session, one process.** Each new thread in the editor starts its
  own `subrosa-code __acp-session` process, with what a `subrosa-code run`
  has: the backend, the completion proxy, the egress proxy, the code rules,
  the jail, and the runtime's own ACP server (`hermes acp`) in a home of its
  own. Two threads never share a runtime, an environment, a home or a temp
  folder. Opening a thread takes about 8 seconds.
- **The folder is the one the editor opens.** Sub Rosa checks it as any
  working folder (never a temp folder, never the app's data folder).
- **Trust comes from Sub Rosa, never from the editor.** A folder you have
  not approved opens read-only: the agent reads and answers, every write is
  refused, and the thread says so. Approve a folder in Sub Rosa, or in a
  terminal:

  ```sh
  subrosa-code trust ~/code/my-project            # shows what it brings, and its fingerprint
  subrosa-code trust ~/code/my-project --fingerprint <the one shown>
  ```

  The answer holds for the folder as it was shown: if it changes, it is
  asked again. Nothing the editor sends can approve a folder.
- **Approvals come to the editor.** An edit, a command the rules ask about,
  a check: each reaches the editor's approval prompt with two choices, once
  or no. A command the rules ask about is shown first as Sub Rosa's code
  service judged it, whole, its control characters made visible, beside
  the request as the runtime sent it; one too long to show in full is
  refused, and the thread says how long it was. "For this session" and "always" are kept by Sub Rosa, not offered
  here. With no answer within 45 seconds, Sub Rosa refuses and the thread
  says why (the runtime itself would refuse at 60 seconds without a word).
- **Auto mode is off.** The only mode is "ask before edits". The editor's
  mode switch and its other settings are refused.
- **The model and the budget** are the ones `acp` was started with. Each
  thread has its own budget; a thread that reaches it stops its turn and
  refuses the next prompt, saying so.
- **The key** is Sub Rosa's own (the keychain item the app keeps; in a debug
  build, `SUBROSA_DEV_API_KEY` given to `acp`). The editor never sees it, and
  no `env` entry should hold it.

## What works, and what is missing

Works: prompts with text, images and embedded files; streamed answers;
tool calls with their status; an edit's diff, shown in its approval;
the plan when the agent writes one; usage; `session/cancel`; several
threads at once; the code rules' questions, as sentences; a read-only
session on a folder not approved; the jail and its network filter; the step
timeline of a writable session (`subrosa-code steps <run>` lists it, and the
run shows in Sub Rosa's runs).

Missing, as `initialize` says (`_meta.subrosa.lost`):

| What | Why |
|---|---|
| The agent asking you a question mid-turn (`clarify`) | not in the runtime's ACP toolset |
| Commands that need your password (sudo), and asking you for a secret | the runtime's ACP server has no prompt for them |
| Subagent steps | its ACP server reports a tool's start only |
| Compress and branch, undo of a turn | not ACP methods there |
| A background command waking the agent | no completion poller in its ACP server |
| Loading, resuming, listing or forking a thread | a thread ends with its tab (`loadSession: false`) |
| The editor's MCP servers | not started: Sub Rosa's own tools only |
| The editor's file system and terminal | the agent does its own file work, under the jail |

Without the sandbox (Windows, or Seatbelt missing), a thread on an approved
folder opens with the label "No sandbox" and the rules ask about builds and
tests too; a folder not approved does not open there, since nothing could
keep it read-only.

## Zed

Zed is not installed on the bench Mac; the gate was played by a client that
does what Zed does (`scripts/acp-engine-walk.py`, below). In Zed: Agent
Settings, External Agents, Add Agent, Add Custom Agent, then in
`settings.json`:

```json
{
  "agent_servers": {
    "Sub Rosa": {
      "type": "custom",
      "command": "/absolute/path/to/subrosa-code",
      "args": ["acp", "--model", "kimi-k2-7-code", "--budget", "2"],
      "env": {}
    }
  }
}
```

`subrosa-code` is not bundled in the app (ADR-0123): build it from the
repository with `cargo build --features code-cli --bin subrosa-code` and give
its absolute path (`src-tauri/target/debug/subrosa-code`, or under
`$CARGO_TARGET_DIR`). Zed starts it without a terminal, so the Sub Rosa app
must have been opened once on this Mac (it installs the runtime and keeps
the key).
Start a thread with the agent selector of the Agent Panel. Zed's ACP log is
"dev: open acp logs" in the Command Palette; Sub Rosa's is
`<data>/code-cli/hermes-acp-<id>.log`, one per thread.

### Trial in a real Zed (for the lot's close)

1. `subrosa-code trust <a toy repository> --fingerprint <shown>`.
2. Add the agent above, restart Zed, open the toy repository.
3. New thread with Sub Rosa: "The test in test_calc.py fails, fix it."
4. Approve the edit once when Zed asks; the diff is in the prompt.
5. Check the file changed, then send a long request and press stop.
6. Open a second thread on a folder you have not approved: it says it is
   read-only; ask for a file to be written and approve: nothing is written.
7. Close Zed; `ps -axo pid,command | grep __acp-session` lists nothing.

## JetBrains IDEs

JetBrains AI Assistant takes ACP agents (its help, "ACP", 2026.3: no AI
subscription needed, not under WSL; an organization may forbid custom
agents). In the AI Chat, the menu, Add Custom Agent, which opens
`~/.jetbrains/acp.json`:

```json
{
  "default_mcp_settings": {},
  "agent_servers": {
    "Sub Rosa": {
      "command": "/absolute/path/to/subrosa-code",
      "args": ["acp", "--model", "kimi-k2-7-code", "--budget", "2"],
      "env": {}
    }
  }
}
```

The IDE's own MCP servers are offered to agents by its settings
(`use_custom_mcp`, `use_idea_mcp`); Sub Rosa does not start them. Not tried
on this bench.

## The test client

`scripts/acp-engine-walk.py <subrosa-code> <model> <budget> <workdir>` plays
the editor's part with the schema the runtime's SDK freezes (ACP schema
v0.11.2, protocol 1): it approves a toy repository with `subrosa-code
trust`, then runs `initialize`, two sessions at once (one approved, one
not), "fix this test", the approval, the change on disk with its updates, a
command the rules ask about refused, `session/cancel`, a write refused in the
read-only session, and the end, checking that no process is left. It spends
real credits (a few cents with `kimi-k2-7-code`). Without a model, the
facade's own tests run it against a fake session
(`src-tauri/src/code/cli/acp_engine/facade_tests.rs`).
