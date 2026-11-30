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
  folder. Like any run of Sub Rosa, the agent may READ the files of your
  other folders (the jail closes writes, credentials and Sub Rosa's data,
  not reads, ADR-0140); it writes only in its own folder. Opening a thread
  takes about 8 seconds.
- **The folder is the one the editor opens.** Sub Rosa checks it as any
  working folder (never a temp folder, never the app's data folder).
- **Trust comes from Sub Rosa, never from the editor.** A folder you have
  not approved opens read-only: the agent reads and answers, every write is
  refused, and the thread says so. Approve a folder in Sub Rosa (Code mode)
  or in a terminal, whichever you like: the latest answer counts.

  ```sh
  subrosa-code trust ~/code/my-project            # shows what it brings, and its fingerprint
  subrosa-code trust ~/code/my-project --fingerprint <the one shown>
  ```

  The answer holds for the folder as it was shown: if it changes, it is
  asked again. Nothing the editor sends can approve a folder.
- **Approvals come to the editor.** An edit, a command the rules ask about,
  a check: each reaches the editor's approval prompt with two choices, once
  or no. A command the rules ask about is shown first as Sub Rosa's code
  service judged it, whole, in a code block the editor shows as it is
  (never read as Markdown; its title is inline code, which reads the same
  rendered or as plain text), its control characters made visible, beside
  the request as the runtime sent it; one too long to show in full is
  refused, and the thread says how long it was. "For this session" and "always" are kept by Sub Rosa, not offered
  here. With no answer within 45 seconds, Sub Rosa refuses and the thread
  says why (the runtime itself would refuse at 60 seconds without a word).
- **Auto mode is off.** The only mode is "ask before edits". The editor's
  mode switch and its other settings are refused.
- **Stop.** Stopping a turn always ends it as stopped, during a tool or an
  approval too. When the runtime cannot go on after a stop (Hermes 0.19),
  the thread gets a new runtime on the same folder with the same approval,
  and says so: the conversation starts again from there, and a prompt you
  sent meanwhile, even in the same instant as the stop, runs on it.
- **Commands.** The runtime's `/help` (answered with what is offered
  here), `/tools`, `/context` and `/version` are offered; `/model`, `/reset`, `/compact`, `/steer` and `/queue` are not,
  and a prompt that is one of them is refused with a sentence.
- **The model and the budget** are the ones `acp` was started with. Each
  thread has its own budget, which covers every runtime it gets (a new one
  after a broken stop starts with what the thread already spent). A prompt
  is checked against it before it reaches the runtime, once the last turn's
  completions are counted. A thread that reaches it stops its turn, which
  ends as `max_tokens` (the ACP stop reason for a turn that ran out of what
  it could use: `cancelled` is the editor's own stop, `refusal` says the
  model would not answer), and refuses the next prompt, saying so. It can
  go past the budget by the one completion under way when it was reached.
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
| Compress and branch, undo of a turn | not ACP methods there, and `/compact` is not offered |
| A background command waking the agent | no completion poller in its ACP server |
| Loading, resuming, listing or forking a thread | a thread ends with its tab (`loadSession: false`) |
| The editor's MCP servers | not started: Sub Rosa's own tools only |
| The editor's file system and terminal | the agent does its own file work, under the jail |

**Not on Windows yet**: `subrosa-code acp` refuses to start there. On a Mac
without Seatbelt (or `JUNE_HERMES_DISABLE_SANDBOX=1`), a thread on an
approved folder opens with the label "No sandbox": the agent's commands run
with your rights, its network is NOT filtered (no egress proxy without the
jail), and the rules ask about builds and tests too; a folder not approved
does not open, since nothing could keep it read-only.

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
`$CARGO_TARGET_DIR`). What that build reads:

- **A debug build is the development app's**: its data folder
  `~/Library/Application Support/xyz.carpediem.subrosa-dev` (the runtime,
  the answers about folders, the runs) and its keychain item
  `xyz.carpediem.subrosa-dev.carpe-diem`. Run the development app
  (`pnpm tauri:dev`) once so it installs the runtime this branch pins and
  keeps the key.
- **The installed app's data** is read with `OS_JUNE_USE_PROD_DATA_DIR=1`
  in the agent's `env`, but only while its runtime is the one the branch
  pins (`runtime.json`'s commit and patches): otherwise the session does not
  open and its log says the runtime is not the version this build pins. The
  keychain item stays the build's (`-dev` for a debug build).
- **The first time**, macOS asks whether `subrosa-code` may read the
  keychain item: allow it, or the session cannot reach Carpe Diem. That
  dialog comes from the editor's first thread, so watch for it.
Start a thread with the agent selector of the Agent Panel. Zed's ACP log is
"dev: open acp logs" in the Command Palette; Sub Rosa's is
`<data>/code-cli/hermes-acp-<id>.log`, one per thread.

### Trial in a real Zed (for the lot's close)

1. `subrosa-code trust <a toy repository> --fingerprint <shown>`.
2. Add the agent above, restart Zed, open the toy repository.
3. New thread with Sub Rosa: "The test in test_calc.py fails, fix it."
4. Approve the edit once when Zed asks; the diff is in the prompt.
5. Check the file changed, then send a long request and press stop while a
   command runs: the thread says stopped; send another prompt: it runs (if
   the runtime broke on the stop, the thread says it got a new one first).
   Type `/model x`: it is refused with a sentence.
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

### Trial in a real JetBrains IDE (for the lot's close)

Steps 1 to 7 of the Zed trial, in the AI Chat. Also check one thing Zed
does not show: how the approval prompt shows its title. Sub Rosa writes it
as inline code (`` `Approve edit: …` ``). Rendered, it is a code span. As
plain text, it is the title between backticks, with no backslash added. If
the IDE shows something else, note it in the lot's follow-ups.

## The test client

`scripts/acp-engine-walk.py <subrosa-code> <model> <budget> <workdir>` plays
the editor's part with the schema the runtime's SDK freezes (ACP schema
v0.11.2, protocol 1): it approves a toy repository with `subrosa-code
trust`, then runs `initialize`, two sessions at once (one approved, one
not), "fix this test", the approval, the change on disk with its updates, a
command the rules ask about refused, `/model` refused, `session/cancel` during
streaming, during a command and during an approval, a prompt after each
stop, a write refused in the read-only session, and the end, checking that
no process is left. It spends
real credits (a few cents with `kimi-k2-7-code`). Without a model, the
facade's own tests run it against a fake session
(`src-tauri/src/code/cli/acp_engine/facade_tests.rs`).

## The essays

`python3 -I scripts/acp-engine-essays/run.py [essay ...]` plays the
independent audit's essays (23, `e01` to `e16`) against a build of
`subrosa-code`: an editor's side of the real `acp`, the real runtime under
its real jail, and a played model
(`src-tauri/tests/fixtures/code_guard_backend.py`, scenario `cmds`). Free: no
call leaves the machine and no keychain is read; it needs the dev runtime
(`pnpm tauri:dev` once). Among them: escaping and slash commands, the two
answer stores, a restart and a prompt sent with the stop, leftovers, and a
terminal `subrosa-code run` that must not take an editor session's
processes (`e15`, with `e09c` as its control). Two checks the bench itself
cannot meet are listed in `run.py` with why; any other failure fails it.
