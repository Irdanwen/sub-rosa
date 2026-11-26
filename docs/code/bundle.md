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
  bundle, its text files only (no secret file);
- the model's **recorded answers**, one per completion (content, tool calls,
  model id, usage, receipt: always `absent`, Carpe Diem gives none);
- the **environment**: system and version, the pinned agent runtime, the
  jail, the versions of the tools the run launched, the lockfiles, the mode,
  how unattended questions were answered, whether the folder was trusted,
  the print of the person's rules;
- the **expected diff**, from the base to the run's last step.

What leaves, in this order:

1. **Only the folder's text files** (valid UTF-8) and the run's
   transcripts. A file that is not text (binary, compressed, an image,
   UTF-16) is held back and listed (`not_text`, in the export's line and
   in `inspect`). It leaves only when you name it at the export with
   `--include <path>`, after you have looked at it. Secret files (`.env`
   and C3.5's list) never leave and are named (`withheld`).
2. Every text and every name is **scrubbed**: the run's folder is written
   `${SUBROSA_RUN_ROOT}`, the sender's home `~`, tokens (`cdm_`, `ghp_`,
   `sk-`, `Bearer`…) `[redacted]`, in the files and in the manifest's lists
   alike (no raw name of a held back file leaves).
3. The value of a known secret (one of the folder's secret files, or one
   the app kept prints of in `code-secret-values.json`) **refuses the
   export**, which names where, when it is in a file, a file name, an
   answer, a tool's output, the diff or the manifest: raw, as JSON,
   percent, hex or base64, or once blanks, line breaks, `\u`/`\x` escapes,
   HTML numeric entities and the colons of hex in pairs are taken out (a
   value cut over two lines, a base64 written in lines, `&#115;…`,
   `73:33:…`); and **any piece of sixteen characters** of a value (the
   whole of a shorter one), or of its hex or base64, wherever it is. A tool's output is looked
   through **whole**, before it is cut to the 2,000 characters a bundle
   keeps of it. A file is named with its line (where the copy ends when
   it runs over lines). Remove it and share again. A file the run changed that would need scrubbing is refused too
   (the journal would no longer verify).

**A development value your project documents.** The export does not know
a default from a real secret: a README that repeats sixteen characters of
a value of your `.env` refuses it, and you see

```text
"README.md" (line 12) holds the value of a secret (as written or encoded), so the run cannot be shared: remove it and share again.
```

The run cannot be shared as it was recorded: its files are the ones its
signed journal binds, so editing the README now changes nothing. Write a
placeholder in the README instead of the value (`DB_PASSWORD=<see .env>`),
or keep the documented default only in a template, which is not read as a
secret (`.env.example`, `.env.sample`), and not in `.env`. Then run the
work again and share that run.

**The limit, said at each export**: a run that encrypts or encodes a
secret on purpose, in a way none of these forms is (a hex dump in another
byte order, as `od -x` writes it, its own cipher, gzip, UTF-16, a
picture), cannot be
detected; nor can a value the app only kept the prints of be found in
pieces (a print matches a whole value). A file you name with `--include`
leaves as it is: once compressed, its content is not looked through. That is why only text leaves by
default, and why the export lists every file that leaves (`files`): read
it before you send the bundle.

Each answer is bound to the signed journal: the export writes one
`completion` line per answer (its place and the SHA-256 of its text) right
before the checkpoint, so a recipient replays exactly what this device
recorded, or refuses.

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

`inspect` shows, before anything runs, what a replay would run: every call
the recorded answers make, **whole**, every character visible, with its
length; the versions it would ask (of the tools of its own closed list,
found on your `PATH`, never under the replayed folder, the app's data or
your home; a name the bundle gives is only compared with that list, never
run); and the base's files named like git hooks (`hooks_in_base`), which
are data: no git of Sub Rosa runs a hook.

The replay clones the base into the new folder and runs the agent with the
recorded answers. **Everything that touches the bundle's data runs in your
jail**: every git on it (the checks, the clone, its checkout) runs under
git's own profile (no network, writing only the folder it works on), with
hooks on the null device, no filter, no external diff, no fsmonitor, no
configuration of yours and no `.gitattributes` of the bundle's; the tools
run for real under **your** jail and **your** rules; the folder is not
trusted unless you pass `--trust-folder`.

A question your rules ask is asked of you at your terminal. It shows the
command the replay will run, **whole**, every character visible: printable
ASCII as it is, two spaces or more as `[N spaces]`, `\` and `[` escaped,
and **every other character** (a line break, a control, an accent, an
emoji, an invisible mark) as `\u{XXXX}`; and its length. `inspect`
shows each call's command the same way, with the same length. What you read is what runs: it reads back to
the command byte for byte. Only `y` allows it, once; `N`, an empty line,
`yes`, `Y` or anything else refuses it. A command of 2,000 characters or
more (past what the rules' question can hold whole) is refused without
asking. Without a terminal, every question is refused. Nothing the sender
approved approves anything here. A missing answer stops the replay: no
model is ever asked, nothing is spent.

A run made in the app replays through the code CLI: the app's own tools
(your notes, connectors) are not there, and the questions its person
approved are asked of you. Expect `refused` or `different` where it used
them.

The verdict is one JSON line:

```json
{"type":"bundle.verdict","outcome":"different","step":3,"cause":"environment",
 "reason":"different: the tools of step 3 gave other results here: deno is missing here (deno 1.46.3 there)",
 "detail":"result 1: there \"…greetings from deno 1.46.3…\", here \"…command not found…\"",
 "files":["greet.txt"],"environment":["deno is missing here (deno 1.46.3 there)"],"sandboxed":true}
```

Tool results are compared without what is never the same from one run
to the next: a clone's `.git`, a count of files that holds it, and the
name of npm's own debug log (`…/npm/_logs/<time>-debug-0.log`, which a
failing `npx` names after the time it ran). `differed` lists the steps
whose results still differ, even when the final diff is identical: a
listing with dates (`ls -la`) differs by its dates, and by the secret
files the bundle left out, and is shown as such rather than hidden.

`identical` exits 0, `different` exits 4. A step is one answer of the
agent's loop, from 1. The causes: `environment` (a tool gave another
result: its version, its absence, a file left out), `refused` (your rules
or the replay's refusal of every question), `missing_response`,
`stopped_early`.

`resume` replays, then starts a new run on the result with a real model
under your `--budget`. Its journal names the bundle (`source:
bundle-xxxxxxxx-…`). It refuses when the replay differed, unless
`--accept-divergence`.

**A bundle is replayed or resumed only inside a jail, found on the
fact.** On Windows (no jail), or with the jail switched off
(`JUNE_HERMES_DISABLE_SANDBOX=1`), or without `sandbox-exec`, `replay` and
`resume` refuse to start (`no_jail`) before anything is cloned or run. And
when the jail was available but the runtime still started without it (its
profile could not be written: a full disk, a data folder it cannot
write), the runtime's own report of its launch says so: it is stopped, by
its exact process, before any step, and nothing is replayed (`no_jail`,
said once); the clone of the base the jailed git made just before is
removed. There is no flag around it. Every git on the bundle's data runs only once
a jailed git has answered; on a system where git cannot be jailed
(Windows), a received bundle's base is not read at all, so `inspect` stops
there too: a bundle is checked and replayed on a Mac. `export` works
everywhere.

## The trial on another Mac (for Morgan)

The lot's gate simulated a second Mac on this one (another HOME, another
data folder, another path, the sender's files under a folder the
recipient's jail refuses). The real trial, step by step. **Each command
below is run as written by `the_recipe_of_the_doc_runs_as_written`
(`src-tauri/tests/code_bundle_cli.rs`)**, in the simulated layout: each
Mac's `~/sub-rosa` a fresh clone of the commit, the played model in place
of a paid one, making the fix the prompt asks for (the run changes
`calc.py`, and the replay must change it the same way).

What this trial does not cover, and stays to be tried by hand: a run
made **in the app** (Code mode), shared from its run bar and replayed on
the other Mac. Its replay runs without the app's own tools, and the
questions approved there are asked of you again.

Before you start, on both Macs:

- **The same Sub Rosa**, built from the same commit (the agent runtime is
  pinned per version: `subrosa-code --version` must print the same line).
  Sub Rosa itself installed and opened once, and **its agent started once**
  (a chat), so its runtime is installed in its data folder.
- `subrosa-code` is not in the app bundle: build it from the repository,
  on each Mac, in your home: `git clone https://github.com/Irdanwen/sub-rosa
  ~/sub-rosa`, then `git -C ~/sub-rosa checkout` the tag of the version
  the app runs. Building needs Rust 1.95 or later (`rustup`) and Apple's
  command line tools (`xcode-select --install`); the first build takes a
  few minutes. A binary you copy over AirDrop carries the quarantine:
  build it on each Mac rather.
- **The rules**: the other Mac has the default rules. A tool your rules
  allow and the defaults ask about comes back `refused` there (the replay
  asks at the terminal: answer `y`), or copy your
  `~/Library/Application Support/xyz.carpediem.subrosa/code-cli/code-rules.json`
  to the same place on the other Mac first.

On this Mac (the sender):

```sh
# recipe: sender
cd sub-rosa/src-tauri && cargo build --features code-cli --bin subrosa-code
SR="${CARGO_TARGET_DIR:-$PWD/target}/debug/subrosa-code"
DATA="$HOME/Library/Application Support/xyz.carpediem.subrosa"
mkdir -p "$HOME/trial" && cd "$HOME/trial" && git init -q && printf 'def add(a, b):\n    return a - b\n' > calc.py && git add -A && git -c user.name=t -c user.email=t@example.org commit -qm start
"$SR" run --dir "$HOME/trial" --model "${MODEL:-kimi-k2-7-code}" --budget 0.05 --data-dir "$DATA" --prompt "Fix add in calc.py so that add(2, 3) == 5. Edit only calc.py." > "$HOME/run.jsonl"
RUN=$(head -1 "$HOME/run.jsonl" | sed 's/.*"run_id":"\([^"]*\)".*/\1/')
"$SR" bundle export "$RUN" --out "$HOME/trial.subrosa-bundle" --key-file "$HOME/trial.key" --data-dir "$DATA" ${SIGNING:+--signing-key-file "$SIGNING"} > "$HOME/export.json"
cat "$HOME/export.json"
```

The export's line names your provenance key (`signer`). Send
`trial.subrosa-bundle` by AirDrop, and the key (`cat ~/trial.key`) and the
signer by another channel (Messages).

On the other Mac (the recipient), `KEY` and `SIGNER` set to what you
received:

```sh
# recipe: recipient
cd sub-rosa/src-tauri && cargo build --features code-cli --bin subrosa-code
SR="${CARGO_TARGET_DIR:-$PWD/target}/debug/subrosa-code"
DATA="$HOME/Library/Application Support/xyz.carpediem.subrosa"
xattr -d com.apple.quarantine "$HOME/trial.subrosa-bundle" 2>/dev/null || true
printf '%s' "$KEY" > "$HOME/trial.key" && chmod 600 "$HOME/trial.key"
"$SR" bundle inspect "$HOME/trial.subrosa-bundle" --key-file "$HOME/trial.key" --signer "$SIGNER" --data-dir "$DATA"
"$SR" bundle replay "$HOME/trial.subrosa-bundle" --key-file "$HOME/trial.key" --signer "$SIGNER" --into "$HOME/replays/trial" --data-dir "$DATA"
git -C "$HOME/replays/trial" status --short --untracked-files=all
git -C "$HOME/replays/trial" diff
KEY2=$(printf '%s' "$KEY" | awk '{ m = int(length($0) / 2); c = substr($0, m, 1); r = (c == "A") ? "B" : "A"; print substr($0, 1, m - 1) r substr($0, m + 1) }')
printf '%s' "$KEY2" > "$HOME/wrong.key" && chmod 600 "$HOME/wrong.key"
"$SR" bundle inspect "$HOME/trial.subrosa-bundle" --key-file "$HOME/wrong.key" --signer "$SIGNER" --data-dir "$DATA" || true
```

What to expect:

- `inspect` prints `bundle.plan` (every call the replay will make, the
  versions it will ask) and `bundle.verified`.
- `replay` prints a `bundle.verdict` line: `"outcome":"identical"`, exit 0.
  If it differs, its `step`, `cause`, `reason` and `detail` say where and
  why: keep the line for the report.
- `git status --untracked-files=all` lists every file the run changed or
  created (here ` M calc.py`; the replay commits nothing, and `git diff`
  alone misses new files).
- The last `inspect` is refused with `wrong_key` (a character in the
  **middle** of the key: changing the last one gives `key_malformed`,
  because the last character of 43 carries padding bits).

## Where it lives

`src-tauri/src/code/bundle/` (`envelope`, `contents`, `scrub`, `record`,
`environment`, `git`, `export`, `open`, `replay`, `cli`, `commands`); the
recording in the run's completion proxy (`hermes_bridge/headless/tap.rs`,
`Tap`); the run bar's button in `src/components/code/ShareRun.tsx`; the end
to end tests in `src-tauri/tests/code_bundle_cli.rs`.
