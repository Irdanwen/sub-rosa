# ADR-0143: A run is shared as a signed bundle, replayed under the recipient's rules

Date: 2026-11-23. Status: accepted. Lot C8.8 of the Code plan (idea 11, "a
replayable, encrypted session"). Builds on
[ADR-0131](0131-a-run-s-provenance-is-a-signed-hash-chain-exported-as-a-git-note.md)
(the provenance journal), [ADR-0124](0124-the-code-timeline-observes-and-attributes-every-write-it-never-intercepts.md)
(the steps and their shadow trees), [ADR-0126](0126-code-rules-judge-each-command-and-ask-what-they-cannot-read.md)
(the rules, project trust, secret files), [ADR-0127](0127-a-run-reaches-the-network-only-through-its-own-proxy.md)
(the run's proxies), [ADR-0049](0049-accounts-synchronise-ciphertext-without-hosting-inference.md)
and [ADR-0050](0050-vault-admission-uses-an-out-of-band-secret.md) (the
account's envelopes and its out-of-band secret). No migration (090 unused).

## Context

A person wants to hand a run to someone else: a colleague who reviews it, a
maintainer who must see the bug happen, themselves on another Mac. A link to
a transcript kept by a server is what other tools offered (one withdrew it on
2026-10-15: the transcript sat in clear on its server). Sub Rosa has no
server for this, and a transcript proves nothing: the recipient wants the
run to happen again, on their machine, and to see whether it gives the same
result.

A run is a loop: the model answers, the runtime runs tools, the tool results
go back to the model. To run it again without a model, the answers must be
kept; to check it ran the same, the result must be compared with what the
sender's device recorded and signed (ADR-0131). And what the recipient
receives is someone else's data: it must not be able to run anything,
approve anything or learn anything private of the sender.

## Decision

1. **A bundle is one file, sealed with the account's own envelope.**
   `subrosa-bundle/1`, a header line (`bundle` id, chunk count, a key
   check), then the clear contents in 4 MiB chunks, each sealed with
   `account::crypto::seal_binary` (AES-256-GCM, a fresh 96-bit nonce) under
   the additional data `subrosa:code-bundle:v1:<bundle>:<index>:<count>:<check>`:
   a chunk moved, dropped, added, taken from another bundle or repeated
   does not open, and a repeated one is named (`replayed_chunk`). The check
   is `purpose_check`, the account's HKDF-SHA256 derivation of the admission
   verifier (ADR-0096), so a wrong key is told from altered ciphertext
   without opening anything. **No new cryptography**: the envelope is the
   account's, the signature C8.2's.
2. **The key is a random 256-bit secret handed out of band**, written as 43
   base64url characters, exactly as the account's recovery and pairing
   secrets (ADR-0050), and fresh per bundle with one context per chunk, as
   a share's key is ([ADR-0053](0053-a-share-is-a-dated-envelope-the-server-cannot-open.md)),
   without the service that holds a share's ciphertext nor the link that
   carries its key. The CLI writes it to `--key-file` (owner only) or
   shows it once; the app shows it once beside the saved file. It never
   reaches a command line (`--key-file -` reads stdin). No server and no
   link exist.
3. **What a bundle holds** (its *manifest* names every part by its SHA-256,
   canonical JSON as ADR-0131's lines, signed with Ed25519 over
   `subrosa-bundle/1 manifest\n` and its bytes, by the device's provenance
   key, the one that signs the journal):
   - the run's **journal**, as its provenance note, closed by a `commit`
     checkpoint on the **expected commit** (below) through C8.2's own
     `seal_commit`: C8.2's verifier compares that commit's diff with the
     journal's writes, file by file;
   - the **base**: the run's step 0, from its shadow store, as the base
     commit of a `git bundle`. The base and expected commits are written
     byte for byte by Sub Rosa (fixed author, date and message, no
     signature), so the recipient computes the same object names;
   - the **expected diff**: `git diff-tree -p --binary --full-index` from
     the base to the last step's tree;
   - the **completions**, one by one: the request's order and turn, the
     person's message that opened the turn, the print of the tool results
     the request carried, the answer (content, reasoning, tool calls, model,
     id, usage) and the receipt, written `absent` (Carpe Diem gives none,
     ADR-0128);
   - the **print of the environment**: the system and its version, the
     pinned runtime, the jail, the versions of the tools the run launched
     (asked only of a closed list of programs, found on the `PATH` the
     agent's runtime gets (`toolchain::runtime_path`: the login shell's,
     the usual install places, the inherited one), never in the run's
     folder, with `--version` and five seconds), the base's
     lockfiles, the mode, how unattended questions were answered, whether
     the folder was trusted, and the print of the person's rules.
4. **Recording.** The run's completion proxy (ADR-0127) records each
   completion it answers (a loopback pair relays the bytes and keeps a
   copy) in `<data>/code-bundle/recordings/<run>.jsonl`, outside the jail,
   with the facts of the run beside it. The CLI's runs and the app's Code
   mode runs are recorded; an external engine's are not (it is not replayed
   by Sub Rosa's runtime), and its bundle is refused.
5. **Nothing secret leaves.** The secret files of C3.5's
   list are left out of the base and of the expected diff, and named in the
   manifest. Every text (files, answers, the person's messages) is
   scrubbed: the run's folder becomes `${SUBROSA_RUN_ROOT}` (the replay puts
   its own back), the sender's home `~`, every value C3.5's extraction finds
   in the secret files `[redacted]`, and the diagnostics' token prefixes
   (`cdm_`, `ghp_`, `sk-`, `Bearer `…) `[redacted]` where a token starts a
   word. A file the run **changed** that the scrub would alter is refused at
   export: its object would no longer be the one the journal committed to,
   and the bundle would not verify (fail closed). The journal is checked as
   a note is (ADR-0131, "Export").
6. **A received bundle is untrusted input.** In order, before anything
   runs, the first failure being the refusal: the key, every chunk, the
   manifest's shape and signature by a key the recipient trusts (`--signer`,
   `--trusted`, or this device's own: the sender's key travels out of band
   too), the journal the manifest names and of its run, the base the
   manifest names, the expected diff that rebuilds from the base the very
   commit the checkpoint signs, C8.2's verification of the journal against
   that commit's diff, and every completion. Then:
   - the replay's folder is a new clone of the base, **not trusted** unless
     the person passes `--trust-folder` (project trust, C3.2);
   - **no recorded approval approves anything**: every call is judged
     again by the recipient's rules and jail, and the replay answers every
     question `deny` (no one is there), which the verdict says;
   - the recorded answers are model text: when the injection firewall
     (C8.1) merges, they enter it as untrusted text (`_pilot/suivis.md`).
7. **The replay costs nothing and never asks a model.** The CLI's loop runs
   with no key and no backend: the run's completion proxy answers from the
   bundle (`Player`), the recorded answer of the next step, the run's folder
   put back in its texts. A request with no recorded answer gets a refusal
   and stops the run: "different: missing response at step N".
8. **The verdict.** The replay's last step, scrubbed the same way, is
   compared with the expected commit's tree: `identical`, or `different`
   with the first step that diverged and why: the tool results a request
   carried differ from the recorded ones (`environment`, with what differs
   in the print: a tool missing, another version, other rules), a call of
   that step was refused here (`refused`), an answer is missing
   (`missing_response`), or the agent ended its turn early (`stopped_early`).
   A step is a completion of the agent's loop, numbered from 1.
9. **Resuming** replays, then starts a **new run** on the replayed folder
   with a real model and the recipient's `--budget`: its own journal, whose
   `run.started` `source` names the bundle (`bundle-xxxxxxxx-…`, the id in
   four groups so no part reads as a secret); the replay's run says
   `replay-…`. It is refused when the replay differed, unless
   `--accept-divergence`.
10. **Windows.** Export and replay run without a jail, said on stderr and in
    the verdict (`sandboxed: false`); the rules ask by default there, so a
    replay refuses every such question, and says so.

## Gate

The plan's gate is "a bundle replayed on another Mac gives the same final
diff". There is no other Mac here, so it is simulated (decision 6 holds it):
another HOME, another data folder, a clone in another path, the sender's
home, data and folders under the recipient's `Application Support` where
its jail refuses every read (`the_jail_refuses_the_replay_any_read_of_the_sender_s_files`).
The trial on a real second Mac is in docs/code/bundle.md.

Measured on 2026-11-23 (`tests/code_bundle_cli.rs`, the real runs through
Carpe Diem's `/v1` with `kimi-k2-7-code`, 0.056 $ in all):

- **6 of 6 real runs replayed identically on the other Mac** (corrected
  by the addendum of 2026-11-24: 4 of them effective, two had an empty
  expected diff): a Python fix,
  a TypeScript edit, a shell run, files created, deleted and renamed (a
  bundle of two chunks), a run of two turns, and a run of a tool of the
  person's. Auto mode is not on this branch: build mode.
- **11 of 11 altered bundles refused before anything ran**, each with its
  code, on a real bundle and on a played one: the journal (`journal`), the
  base (`base`), the expected diff (`expected_diff`), an answer changed
  (`response_altered`) or removed (`response_missing`), the environment
  lied about (`signature`), a wrong key (`wrong_key`), a file cut short
  (`truncated`), another run's bundle in this one's envelope
  (`other_bundle`), a chunk replayed twice (`replayed_chunk`), and a diff
  the journal never recorded with the manifest re-signed by the sender's
  own key (`diff_vs_journal`). No replay folder was made, no run started.
- **3 of 3 honest divergences**, each "different" with the step and the
  reason: the tool missing here (`environment`, "deno is missing here"),
  another version of it here (`environment`, "deno: deno 1.46.3 there,
  deno 2.0.1 here", the step found from the timeline's writes since the
  tool's output went to a file), a stricter rule here (`refused`); and a
  question approved there refused here, the folder untrusted.
- The jail refuses the replay a read of the sender's files (the kernel's
  "Operation not permitted" in the replay's own result), and a resumed
  run's row and journal name its bundle.

## Consequences

- A person can share a run without any server: one file and one key, each
  by its own channel.
- A replay proves what the recipient's machine does with the same answers,
  not what the sender's did: the journal (C8.2) is what the sender's device
  signed, and the TEE attests the inference only (ADR-0131).
- A run whose changed files hold a token or the folder's path cannot be
  shared until they no longer do. A secret file the run needed is missing
  from the replay: its divergence is honest, said as the environment.
- The app's runs record their completions from this version on; an earlier
  run, an external engine's, or a plan run (no timeline) is refused, with
  the reason.
- Recordings stay on the device, outside the jail, with the run's other
  records; they are not synchronised.

## Alternatives rejected

- **A passphrase.** The account derives nothing from a human secret
  (ADR-0050: recovery material is uniform entropy): a passphrase would need
  a new password derivation and its parameters, new cryptography by
  another name, and an offline attacker holding the file could try
  passphrases at leisure. The PIN's scrypt (ADR-0084) is sized for a local,
  rate-limited six-digit PIN, not for this.
- **The recipient's public key** (HPKE, which the pairing uses). The
  recipient would need a published key, which only an account gives, and
  the key would still travel out of band to be trusted: the same channel,
  one more step, and a second envelope.
- **A shared link, or the account's storage.** Exactly what was withdrawn
  elsewhere; and the account stores ciphertext for the person's own
  devices, not for other people.
- **Record the requests, and replay them against the model.** Costs money,
  and a model does not answer twice the same: the replay would prove
  nothing. Recording answers, and comparing the tool results the requests
  carry, finds the first step where the two machines differ.
- **Ship the final tree, or the commit, in the git bundle.** The recipient
  would hold the answer before replaying; the diff in the manifest, rebuilt
  into the commit the journal signs, proves the same without it.
- **Carry the sender's approvals and trust.** A bundle would then approve
  calls on the recipient's machine: refused by decision 6.
- **Fall back to the model on a missing answer.** Silent spending, and a
  replay that is no longer one: refused by decision 7.

## Addendum 2026-11-24: second pass, after the audit (5.0/10)

The audit found one high fault and six medium ones. This addendum amends
decisions 3, 5, 6 and 7 and the gate.

1. **Nothing a bundle names runs outside the recipient's jail (É1).** The
   print of the environment is data, never a command. The first version
   asked each tool the bundle's print named for its version, by a name a
   sender could write as a path (absolute, `../`, a script of the base or
   one the replay wrote): the recipient ran it outside the jail. Now:
   - each side takes its own print from its **closed list** of tools
     (`environment::KNOWN_TOOLS`), bare names resolved on the `PATH` the
     agent's runtime gets;
   - the candidate is canonicalised (links followed) and **never run** when
     it lies under the run's or the replay's folder, the app's data or the
     home ("found where it is not run");
   - a name a bundle gives is only compared, as a string, with that list:
     one off it is said "unknown tool, ignored" and never resolved;
   - `inspect` shows what a replay will run: the versions it will ask, and
     every call the recorded answers make.
2. **Each answer served is bound to the signed journal (M3).** The export
   appends one `completion` line per recorded answer to the run's journal,
   right before the checkpoint that closes it on the expected commit:
   `{n, turn, kind, answer, calls}`, where `answer` is the SHA-256 of the
   answer as the bundle carries it, and each call its tool, the SHA-256 of
   its arguments and the keyed print of its id (the print the journal's
   decision and write lines name it by). This is a new line type of the
   provenance format, added in place since version 1 shipped in no release
   (as ADR-0131's own addendum did); `verify.rs` and the third-party
   `scripts/provenance_verify.py` know it. Before anything runs, the
   recipient requires:
   - the answers to be exactly those lines, one for one, byte for byte, in
     order, their turns the journal's (a bundle without answers whose
     journal names calls is refused, never "verified");
   - the manifest and every checkpoint of the journal to be signed by the
     **same key**, trusted as one identity (`other_signer` otherwise);
   - the manifest's model and mode to be the ones the journal started.
3. **A secret's value is never carried, in any form (M2).** The export
   looks for every value of the run's secret files (on disk, ignored ones
   included) and every value the app kept prints of
   (`code-secret-values.json`), in each of C3.5's forms
   (`secret_values::forms`: raw, JSON, percent, hex, base64 at each
   alignment), in every file, file name, answer, tool output and the diff.
   The export is **refused**, naming the file or the answer. Rewriting the
   value instead would change an answer the journal binds. Token-shaped
   words in file names are scrubbed like texts.
4. **The recipient answers, never the sender (M5).** A replay asks each
   question the recipient's rules raise at the recipient's terminal (`y`
   allows the call once); without a terminal it is refused. Neither a
   replay nor a resumption ever trusts the folder unless the person passes
   `--trust-folder`. The "Share the run" dialog and the doc say what an app
   run loses in a replay: the app's own tools, and the approvals given
   there.
5. **Bounds and order.**
   - The file's size is checked before it is read, the number of chunks
     (every chunk but the last is full) and of answers are bounded, and
     repeated chunks are found by a set.
   - The journal is verified before any git runs.
   - The expected diff's paths must be ones the closing checkpoint names,
     and its declared binary sizes bounded, before `git apply`.
   - A git bundle that carries anything but the base commit (another
     reference, a stray object) is refused.
   - A folder written in ASCII-escaped JSON is still the run's root mark.
   - The verdict says nothing of a jail when no turn ran, mentions the
     rules only when the replay differed, and the print of tool results
     leaves out what a clone's `.git` always shows differently.
6. **The corpus counts runs that changed something.** The first pass
   counted six runs, but two of them had an empty expected diff (their
   only tool had been refused on the sender's side): four were effective.
   The corpus now refuses an empty diff, and it was redone with a real
   TypeScript edit (the folder trusted on both sides, since a TypeScript
   write is linted) and a real shell run allowed by the default rules.

Measured: see the second report (`_pilot/p8-c88/rapport-pass2.md`) and
the matrix.

## Addendum 2026-11-24: third pass, after the second audit (6.0/10)

The second audit found one high fault and five medium ones. This addendum
amends the second addendum's points 1, 3 and 4 and decision 7 (Windows).

1. **Everything that touches a bundle's data runs in the recipient's
   jail, git included (É2).** The clone, its checkout, the scratch
   repositories that check the base and rebuild the expected commit, and
   every other git on the bundle's content run under git's own Seatbelt
   profile (`repo_git::for_bundle`, ADR-0124's profile): no network,
   writes only in the folder the command names. Besides, never instead:
   `core.hooksPath` on the null device (the first version wrote a
   relative path, which git read from the replayed tree: an honest base
   that carried `.subrosa-no-hooks/post-checkout` ran it outside the jail
   at the clone), the factory's closed configuration (`core.fsmonitor`
   off, no filter, no external diff, no system or global configuration),
   attributes read from the empty tree alone (never a `.gitattributes`
   the bundle carries), `protocol.file.allow` only for the command that
   reads the git bundle, `safe.directory` exactly the folder written,
   links checked out by the clone alone. `inspect` lists the base's files
   named like git hooks, as data.
2. **No replay without a jail (M10).** `replay` and `resume` refuse to
   start (`no_jail`) on a machine without one (Windows, Linux,
   `JUNE_HERMES_DISABLE_SANDBOX`, `sandbox-exec` missing), before anything
   is cloned and before any runtime starts. There is no flag around it:
   the bundle is someone else's, and the rules alone are not a jail.
   `inspect` stays available. This supersedes decision 7's "Windows runs
   without a jail" for the recipient's side: the sender exports anywhere.
3. **What the person approves is what runs, whole (M9).** The question
   shows the command the rules' card names (the plugin's
   `subrosa-rule-approval` card, never the runtime's label), never cut,
   every character visible (`\n`, `\u{…}`, `[N spaces]`, `\\`, `\[`), with
   its length; the text shown reads back to the command byte for byte.
   Only `y` allows. A command of 2,000 characters or more (the card's own
   bound, `MAX_RULE_SHOWN`: past it the card may have cut it) is refused
   without asking. `inspect` shows each recorded call the same way.
4. **We stop chasing the forms of a secret (M2).** Three rules, in order:
   - only the folder's **text** files (valid UTF-8, no NUL) and the
     transcripts leave by default; anything else is held back, listed
     (`not_text`) in the export's line and in `inspect`, and leaves only
     when the person names it (`--include <path>`), after seeing it;
   - the search reads each text **whole**, before any cut, as written and
     normalized (blanks and line breaks taken out, `\u` and `\x` escapes
     decoded, ASCII in lower case); the recording keeps tool results
     whole, and the export cuts them to `MAX_RESULT_CHARS` only after;
   - a known value (the folder's secret files, the prints of
     `code-secret-values.json`) raw or normalized, or twelve characters or
     more of one left at a cut, refuses the export, saying where.
   **The limit, written and told at each export**: a run that encrypts or
   encodes a secret on purpose, in a way none of these forms is, cannot be
   detected. That is why only text leaves by default and the export lists
   every file that leaves.
5. **No raw name in the manifest (M11).** Held back and scrubbed files are
   named by their scrubbed names; a name that carries a known value
   refuses the export, held back or not; the manifest's canonical text and
   the list of files that leave are looked through before anything is
   signed.
6. **Lows.** The recording's tap is an in-memory pipe
   (`tokio::io::duplex`), no socket another process could reach first
   (the provider proxy's writers take any writer). The verdict compares
   tool results read whole (without what a clone's `.git` shows
   differently) when the bundle kept them whole, never says how the
   sender's unattended requests were answered, and its detail points at
   the first character that differs.
7. **What the signature does not prove (N9).** The sender holds the key
   that signs both the journal and the answers: they can bind answers
   their run never received (edit their own recording before the export).
   The holder of the key is the bundle's author; a replay proves what that
   author signed, not what a model said.

Measured: the third report (`_pilot/p8-c88/rapport-pass3.md`) and the
matrix.

## Addendum 2026-11-25: fourth pass, after the third audit (8.0/10)

The third audit found no high fault and one medium one. This addendum
amends the third addendum's points 2, 3 and 4.

1. **The jail is found on the fact, never assumed (M12).** A replay or a
   resumption gives the runtime its turn only when the runtime's own
   report of its launch says it is in the jail (`sandboxed`), not when a
   jail is merely available: a runtime that started without its profile
   (it could not be written: a full disk, a data folder it cannot write)
   is stopped by its exact process before any step, and the bundle is
   refused (`no_jail`). Git the same: every git on a received bundle's
   data runs only once a jailed `git --version` has answered; where git
   cannot be jailed (Windows), a received bundle's base is not read, so
   `inspect` stops there too. This supersedes the third addendum's
   "`inspect` stays available" for Windows.
2. **What is shown: everything outside printable ASCII is escaped.** No
   hand-kept list of invisible characters: in the question and the plan
   of `inspect`, every character outside 0x20 to 0x7E is shown as
   `\u{XXXX}`, the single space aside, runs of spaces counted. The plan
   measures the command (the object the question asks about), never the
   arguments' JSON.
3. **Partial copies.** Any piece of sixteen characters of a known value
   (the whole of a shorter one), anywhere in the whole text as written or
   normalized, refuses the export. This takes in the rule on the start of
   a value at a cut, which is removed (the audit's MY4 has no object
   left). Normalization also decodes HTML numeric entities and drops the
   colons of hex in pairs; a hex dump (`xxd`) is not decoded and stays
   under the written limit, named in the doc as an example. A value known
   only by its prints is matched whole.
4. **The manifest's re-reading is guarded** by a test where only a tool's
   version, at the export, carries the value.
5. **npm's timestamped debug log** is left out of the comparison of tool
   results by a written rule on its exact form (the message, then a path
   ending `npm/_logs/<time>-debug-<n>.log`).

Measured: the fourth report (`_pilot/p8-c88/rapport-pass4.md`) and the
matrix.

## Addendum 2026-11-26: finishing pass, after the fourth audit (9.5/10)

The fourth audit found no high and no medium fault. This pass closes four of
its low ones and amends the fourth addendum's points 1, 2 and 3.

1. **A replay refused for its runtime's jail leaves no clone.** The base is
   cloned, by the jailed git, before the runtime reports its jail; when the
   runtime then reports none, the clone is removed by the app (a link in its
   place is never followed, a link inside it is removed as a link), and the
   refusal is said once, on the bundle's own line and stderr: the run under
   it no longer writes it a second time.
2. **The pieces of a value's encodings.** Nothing is decoded: each known
   value is encoded (hex in lower and upper case, base64 standard and
   URL-safe at the three byte alignments) and the rule of sixteen
   characters applies to those encodings as to the value, as written and
   normalized. A consequence: an `xxd` dump of a value is now found (its
   hex column reads as the value's hex once its blanks are taken out). What
   stays under the written limit: a dump in another byte order (`od -x`),
   the run's own cipher, compression.
3. **A refused file is named with its line** (where the copy ends when it
   runs over lines), and the doc says what a person who documents a
   development value sees and how to share such work.
4. **The plan counts the command when its JSON holds a lone surrogate**
   (`\ud800`), shown `\u{D800}` and counted as one character, as the
   question does elsewhere.
5. **npm's rule is held to its exact form by a test** (another path after
   the same words, or a log of another name, stays a difference).

The audit's MZ3 (the jailed `git --version` probe) stays as a belt: it is
equivalent on macOS, where every git of a bundle is built through
`sandbox-exec` with no fallback.

Measured: `_pilot/merge/rapport-c88.md`.

## Addendum 2026-11-26: merged with the auto mode and its firewall (C8.1, ADR-0141)

What a bundle hands the runtime is text received from a third party. A
replay's player puts the sender's prompt of each turn and each recorded
answer (its text, its reasoning, its calls) in the run's Auto context under
the sources `subrosa_bundle_prompt` and `subrosa_bundle_answer`, which the
shared table of sources does not name, so `other`. The CLI does not record a
replay's turn as the person's words (`replay::person_wrote`), so the judge
has no `<person>` block for it, and an approval claimed in a bundle's text
taints the run like any untrusted piece. Text never grants
(`authority::may_grant`). A replay is still never in Auto (`mode_of`: plan
or build only), and its questions are still asked at the recipient's
terminal (`y` alone), never by C8.1's card decision. A resumption's prompt
is the person's, typed on this device.

The provenance journal already knows a replay: its row's and journal's
`source` names the bundle (`replay-…`, `bundle-…`); the judge's decisions
(C8.1's lines `permission` of judge `auto`) cannot occur in a replay.
