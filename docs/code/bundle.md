# Sharing a run as a bundle

Lot C8.8, [ADR-0143](../adr/0143-a-run-is-shared-as-a-signed-bundle-replayed-under-the-recipient-s-rules.md).
A finished code run becomes one encrypted file. The person who receives it
replays it on their machine (the tools run again, the model's recorded
answers are served instead of a model) and learns whether it gives the same
diff, or resumes from it with a real model. There is no server and no link:
the file goes one way, its key another.

## What a bundle holds

- the run's **provenance journal** (C8.2, ADR-0131), closed by a checkpoint
  on the expected commit and signed by the sending device's provenance key;
- the **base**: the folder when the run started (its step 0), as a git
  bundle, without its secret files;
- the model's **recorded answers**, one per completion (content, tool calls,
  model id, usage, receipt: always `absent`, Carpe Diem gives none);
- the **environment**: system and version, the pinned agent runtime, the
  jail, the versions of the tools the run launched, the lockfiles, the mode,
  how unattended questions were answered, whether the folder was trusted,
  the print of the person's rules;
- the **expected diff**, from the base to the run's last step.

Nothing secret is in it. Secret files (`.env` and C3.5's list) are left out
and named; every text is scrubbed: the run's folder is written
`${SUBROSA_RUN_ROOT}`, the sender's home `~`, tokens (`cdm_`, `ghp_`, `sk-`,
`Bearer`…) and the values the secret files held `[redacted]`. A file the run
changed that would need scrubbing is refused at export (the journal would
no longer verify): remove the token or the path from it first.

What can be shared: a finished run of Sub Rosa's own agent (the code CLI,
or Code mode in the app), from this version on. Not an external engine's
run, not a plan run (it changes nothing), not a run recorded before.

## Sending

From the app: the run bar's **Share the run** opens the save dialog, writes
the file, and shows its key once, with this device's provenance key.

From the CLI:

```sh
subrosa-code bundle export run_0193… --out run.subrosa-bundle --key-file run.key
subrosa-code provenance keys        # this device's public key, for --signer
```

Without `--key-file`, the key is shown once on stderr. Give the recipient
three things, the file by one channel, the key and your public provenance
key by another (a call, a message app, in person). `--signing-key-file
<seed>` signs with a key of your own instead of this device's keychain key
(a machine without a keychain, a test); the file must be yours alone.

## Receiving

```sh
subrosa-code bundle inspect run.subrosa-bundle --key-file run.key --signer <their key>
subrosa-code bundle replay  run.subrosa-bundle --key-file run.key --signer <their key> --into ~/replays/run1
subrosa-code bundle resume  run.subrosa-bundle --key-file run.key --signer <their key> \
    --into ~/replays/run2 --budget 0.50 --prompt "Now add the tests"
```

Everything is checked before anything runs, and any failure refuses the
bundle with its reason (exit 1): the key, each chunk, the signature by a key
you trust, the journal, the base, the expected diff against the journal,
every answer. `--key-file -` reads the key from stdin; a key is never typed
on a command line.

The replay clones the base into the new folder and runs the agent with the
recorded answers. The tools run for real, under **your** jail and **your**
rules; the folder is not trusted unless you pass `--trust-folder`; every
question the rules ask is refused, because no one answers during a replay.
Nothing the sender approved approves anything here. A missing answer stops
the replay: no model is ever asked, nothing is spent.

The verdict is one JSON line:

```json
{"type":"bundle.verdict","outcome":"different","step":3,"cause":"environment",
 "reason":"different: the tools of step 3 gave other results here: deno is missing here (deno 1.46.3 there)",
 "detail":"result 1: there \"…greetings from deno 1.46.3…\", here \"…command not found…\"",
 "files":["greet.txt"],"environment":["deno is missing here (deno 1.46.3 there)"],"sandboxed":true}
```

`identical` exits 0, `different` exits 4. A step is one answer of the
agent's loop, from 1. The causes: `environment` (a tool gave another
result: its version, its absence, a file left out), `refused` (your rules
or the replay's refusal of every question), `missing_response`,
`stopped_early`.

`resume` replays, then starts a new run on the result with a real model
under your `--budget`. Its journal names the bundle (`source:
bundle-xxxxxxxx-…`). It refuses when the replay differed, unless
`--accept-divergence`.

On Windows there is no jail: export and replay run, the verdict says
`sandboxed: false`, and the rules' default questions are all refused.

## The trial on another Mac (for Morgan)

The lot's gate simulated a second Mac on this one (another HOME, another
data folder, another path, the sender's files under a folder the
recipient's jail refuses). The real trial:

1. On this Mac, in a scratch copy of a small project, run something short:
   `subrosa-code run --dir ~/tmp/trial --model kimi-k2-7-code --budget 0.05
   --prompt "Fix the failing test in calc.py, then run it"`. Note the run id
   on the first line.
2. `subrosa-code bundle export <run_id> --out trial.subrosa-bundle --key-file
   trial.key`, then `subrosa-code provenance keys` and copy the `cli`
   public key.
3. Copy `trial.subrosa-bundle` to the other Mac (AirDrop); send the key and
   the public key by another channel (Messages).
4. On the other Mac (Sub Rosa installed, opened once so its agent runtime is
   installed): put the key in a file, `chmod 600` it, then
   `subrosa-code bundle replay trial.subrosa-bundle --key-file trial.key
   --signer <the public key> --into ~/replays/trial`.
5. Expected: `"outcome":"identical"`, exit 0, and `git -C ~/replays/trial
   diff` showing the run's change. If it differs, the verdict's `step` and
   `reason` say where and why; keep the line for the report.
6. Then `bundle inspect` with a wrong key (one character changed): refused,
   `wrong_key`.

## Where it lives

`src-tauri/src/code/bundle/` (`envelope`, `contents`, `scrub`, `record`,
`environment`, `git`, `export`, `open`, `replay`, `cli`, `commands`); the
recording in the run's completion proxy (`hermes_bridge/headless/tap.rs`,
`Tap`); the run bar's button in `src/components/code/ShareRun.tsx`; the end
to end tests in `src-tauri/tests/code_bundle_cli.rs`.
