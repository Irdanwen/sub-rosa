# ADR-0131: A run's provenance is a signed hash chain, exported as a git note

Date: 2026-11-19. Status: accepted. Lot C8.2 of the Code plan (idea 1, "a
signed provenance journal"). Builds on
[ADR-0123](0123-code-events-are-one-neutral-contract-with-two-adapters.md)
(the code events), [ADR-0124](0124-the-code-timeline-observes-and-attributes-every-write-it-never-intercepts.md)
(the steps and their shadow trees), [ADR-0128](0128-an-external-engine-reaches-carpe-diem-through-a-metered-passthrough.md)
(what Carpe Diem returns), [ADR-0130](0130-a-run-is-supervised-through-a-sealed-mirror-not-a-socket.md)
(the mirror's filters, the phone's approval key) and
[ADR-0049](0049-accounts-synchronise-ciphertext-without-hosting-inference.md)
(the account). Migration `086_code_run_events.sql`.

## Context

A reviewer who receives a commit an agent wrote wants to know which model
produced it, under which policy, and whether a person changed it afterwards
without saying so. The run already records most facts once: its code events
(ADR-0123), its steps and the git objects of what each wrote (ADR-0124), its
approvals (C6.2), what the operator metered (ADR-0128). None of it is
tamper-evident, none of it leaves the device with the commit, and none of it
can be checked by someone who does not run Sub Rosa.

What can honestly be proved is narrower than "this diff came from a model in
a TEE". Carpe Diem's TEE attests the inference, not what ran on the Mac, and
the operator returns no attestation receipt per completion (measured on
2026-11-14, ADR-0128: `x-carpe-route: tee` and the credits header, no receipt
header). The device can only vouch for what it recorded.

## Decision

1. **One journal per run, appended to only.** `code_run_events` (migration
   086): `(run_id, seq, type, at, body, prev_hash, hash)`, seq from 1 per
   run. Triggers refuse an update, a delete while the run stands, an insert
   that is not `MAX(seq) + 1` linked to the last row's hash (which also
   refuses `INSERT OR REPLACE`), and the replacement of a run that has a
   journal (`runs::create` now inserts only when the run is new, so a
   resumed run's insert never reaches that trigger). SQLite cannot check a
   SHA-256: the triggers keep the order and the links, the verifier the
   hashes. The table is **not synchronised**: the mirror (ADR-0130) stays
   the phone's only view of a run, and the journal leaves the device only as
   a git note the person pushes.
2. **The journal is fed from the seams that exist, never in their place**,
   and is best effort for the run (a line that cannot be written is logged):
   - `runs::create` writes `run.started` (engine, mode, model, source) for a
     new run, app or CLI;
   - every step the timeline writes (`runs::put_step`'s callers: the app's
     persistence task, its rewind, the CLI's flush and rewind) is a `write`
     line with, for each file it names, its folder-relative path when the
     mirror's `safe_relative` admits it (else only its keyed print, below),
     and its git mode and object in the step's shadow tree (`present`,
     `absent`, or `unknown` when the tree could not be read), plus the
     step's attribution (`tool`, `background`, `hand`, `rewind`);
   - the CLI's two emitters (Hermes and ACP) hand each code event to
     `journal::observe`, which queues a copy of those the journal keeps
     (`invocation`, `tool.call`, `approval`, `model.usage`, `error`,
     `run.status`); the journal's own task turns them into bodies of keyed
     prints and vetted words (no command, no text, no absolute path, no
     output);
   - a checkpoint closes the journal when the app lets a run go, when a CLI
     run ends, and at each commit.
   The app's own runs do not report their tool calls or completions as code
   events yet (the webview reads Hermes directly): their journal has the
   start, the writes and the checkpoints. Said in the matrix.
3. **Format, version 1**, for anyone to write their own verifier:
   - *Encoding.* RFC 8785 (JCS) restricted: UTF-8, no whitespace, members
     sorted by key, keys in `a-z0-9_` only, no key twice, strings escaping
     `"` and `\`, `\b \t \n \f \r`, other code points under U+0020 as
     `\u00xx` (lowercase), everything else literal; numbers are integers in
     ±(2^53 − 1) with no fraction or exponent; `true false null`. A text is
     canonical when writing what it parses to gives the same bytes; any other
     line is refused.
   - *Line.* The canonical JSON of exactly
     `{"at","body","prev","run","seq","type","v"}` (`v` = 1, `prev` the
     previous line's hash, 64 zeros for the first); its hash is the SHA-256
     of those bytes, lowercase hex. Each type's body has a closed list of
     fields (`verify::schema`): a v1 verifier refuses a field or a type it
     does not know, so a new one is a new version.
   - *Checkpoint.* A line of type `checkpoint` whose body is
     `{alg: "ed25519", kind: "run_end"|"commit", signed_seq, head, key,
     commit, base, prefix, before_run, signature}`: `signed_seq` and `head`
     name the line right before it; `key` is the Ed25519 public key
     (base64); for a commit, `commit`, `base` (its first parent, `null` for a
     root commit), `prefix` (the run's folder relative to the repository's
     top) and `before_run` (the changes the diff holds that step 0 already
     had: made before the run, read by the device from its shadow store).
     The signature is Ed25519 (RFC 8032, strict verification) over
     `"subrosa-provenance/1 checkpoint\n"` followed by the canonical JSON of
     `{"body": <the body without signature>, "run", "seq", "v": 1}`.
   - *Note.* `subrosa-provenance/1\n`, then every line from seq 1 to the
     checkpoint, one per text line, each ended by `\n`; the last line is a
     checkpoint. Exported with `git notes --ref=subrosa-provenance` on the
     commit.
   - *Receipts.* Each `model.usage` carries
     `receipt: {status: "absent", reason}`: version 1 knows no other status,
     so a receipt that claims anything is refused, never read as present.
     `route_declared` holds what the operator says of its route, as it says
     it, named a declaration; this path does not capture it yet (`null`).
   - *Prints* (after the security review of 2026-11-19). What a line
     names without showing it (a command, a query, a message, a rule, a
     call or request id, a path that is absolute, leaves the folder or
     looks like a secret) is a **keyed print**: HMAC-SHA256 under a
     32-byte secret per run, `code_run_event_keys` in the device's
     database (in 086, not synchronised, gone with its run), over
     `domain || 0x00 || text`, in fields named `*_key`. A bare SHA-256 of
     a command or a name is found again with a dictionary; a keyed print
     is not, without the secret, which never enters a line or a note. A
     verifier never recomputes a print: the chain covers each line as
     written. A file is named by its folder-relative path in clear or by
     its print alone, exactly one; only the path in clear is compared with
     a commit's diff, so a file named by its print alone and changed in the
     commit is a change the journal does not declare (fail closed).
   - *Condensation.* A `condensation` line lists the seqs it forgets
     (ascending, earlier than itself, each once) and its reason; only
     `tool.call`, `model.usage` and `error` lines can be forgotten, never a
     write, an approval, a start or a checkpoint. The display is rebuilt
     from the journal without the forgotten lines (`verify::view`). No
     engine reports its compaction to a code run today, so nothing writes
     one yet; the format, the verifier and the corpus are ready for it.
4. **The key is a new per-device Ed25519 key in the keychain**, one for the
   app and one for the CLI (`xyz.carpediem.subrosa.code-provenance`, `app` /
   `cli`): a keychain item is read without a prompt only by the program that
   made it, and a prompt would hang a run no one watches. The private seed
   never leaves the keychain; the public halves and their fingerprints
   (SHA-256 of the 32 bytes) are listed in `<data>/code-provenance/keys.json`,
   outside the jail, where this device's verifier reads the keys it trusts.
   Neither existing key fits: the phone's approval key (C6.2) lives only in
   an iPhone's Secure Enclave and asks for Face ID at each signature, so a
   Mac cannot sign a run with it; the account's identity key (ADR-0098,
   under ADR-0049) is the account's, sealed to the vault and copied to every
   device, so it is not a device's and it leaves the keychain, and it does
   not exist without an account. A CLI run whose Carpe Diem key came from
   the environment or a service never touches the keychain (ADR-0123): its
   journal is written and stays unsigned, so it is never "verified".
   Waiting on the keychain is bounded (5 s); a checkpoint that cannot be
   signed is not written.
5. **A checkpoint per run end and per commit, not a signature per line.**
   The chain makes each line depend on all before it, so one signature over
   the head covers them; signing each line would add a keychain-held
   operation to every event for nothing a reviewer can check better.
6. **Export at a commit.** The git panel's commit (`code_git_commit`), after
   it succeeds, records the run's pending steps (what the person changed
   since the last one is a `hand` step: declared), seals a `commit`
   checkpoint and writes the note; `subrosa-code provenance attach <run>
   <commit>` does the same for a commit made elsewhere. The note is checked
   before it is written: every line reads, no body (vetted path names set
   aside) holds what the diagnostics' redaction would take, and no absolute
   path of the folder, the repository or the home appears. A note that
   fails is not written. Best effort: the commit stands either way.
7. **The offline verifier**, `subrosa-code provenance verify <commit|file>`
   (`--repo`, `--key`, `--trusted`, `--data-dir`), reads the note and
   nothing else but the trusted keys and, for a commit, `git diff-tree`
   from the base the checkpoint names to the commit. A note is data: git
   is asked for its diff only once the note passed without it
   (`verify::verify_with`), only with the exact object names (40 or 64
   lowercase hex) its signed checkpoint holds, refused before git runs
   otherwise, and always after `--end-of-options` (as `rev-list`,
   `notes show` and `rev-parse` are): a note that names `--output=…` or
   `-c core.pager=…` never reaches git. In order, the first
   fault being the verdict with its line, seq, code and sentence: the
   note's shape; each line canonical, of the same run, at seq = its place,
   linked to the line before, of a known type with exactly its fields; each
   condensation; each checkpoint signing the line before it, of its shape,
   its signature valid and its key trusted; the note ending on a checkpoint;
   the checkpoint naming the commit the note is read from; and every file
   the diff changes, inside the run's folder, equal (mode and object, or
   absent) to the last state the journal recorded for it or to its
   `before_run` entry, every `before_run` entry used. Anything else (an
   unknown key, no checkpoint, a commit note with no repository to compare)
   is "not verified": nothing passes by default. Exit 0 only when verified.
8. **The run bar says it** (`code_run_provenance`, desktop only): "Provenance:
   verified" or "not verified", "· receipts absent", the reason and what a
   TEE does not attest in its title, read on mount and on a click.

## Gate

`corpus_tests.rs` writes 6 healthy and 62 tampered notes to
`src-tauri/src/code/provenance/corpus/` (versioned, a stale file fails the
test): lines removed, duplicated, swapped, reordered and renumbered,
inserted; bodies changed, a chain restitched without the key, restitched and
signed again by another key, a whole note by another key, a signature from
another key or flipped or not base64, a key that is none; another run, a
first line linked to something, seq from 2; a note cut mid-line or before
its checkpoint, a line after the checkpoint, no or another header, an empty
line, non-canonical spacing, an extra key, a float; an unknown type, an
extra or a missing field, an invented receipt (present, or with a quote), a
path outside the folder, a file named by its path and its print both, a
present file without an object, a commit or a base that is a git option, a
run's end
naming a commit, a checkpoint signing an older line or another head;
condensations forgetting a write, the start, the future, themselves, twice,
out of order, or inserted without the key; and diffs changed after the fact
(a file's object or mode, a file added, deleted or restored, a change outside
the folder, another base or commit, no diff, a `before_run` that lies, an
unknown state, a name shown only by its print), and a note copied to
another commit. Measured: **62 of 62
refused, each with the fault it was made to show, and 6 of 6 healthy
verified** (`the_gate_refuses_every_tampered_note_and_no_healthy_one`); the
binary gives the same verdicts on the notes that need no repository
(`tests/code_provenance_cli.rs`), and a real repository round trip refuses a
change committed by hand after the run.

## Cost

Measured in a debug build (`what_a_line_costs`, 200 rounds of the event
corpus, 500 appends to a file database): about 0.17 µs per event on the
emitter's thread (a copy of a kept event, queued), then on the journal's
own task about 52 µs for the body, its keyed prints and its hash and about
0.5 ms for the append; a checkpoint under 1 ms with the key held;
verification about 45 µs per line. Only the first is on a run's path: the
rest runs on a task or in the app's persistence loop, and a `write` line
reads its objects from the shadow tree off the async runtime.

## Consequences

- A reviewer can check a commit without Sub Rosa's database, with the
  public key handed to them out of band (`--key`): the note carries the
  key, but a key is trusted only when the reviewer says so.
- The proof is what the device recorded, signed: not what the model did in
  its TEE, and not the absence of a change made on the device behind the
  timeline's back while nothing watched (the diff check catches only what
  reaches the commit). The CLI and the run bar say so.
- A repository with clean filters (LFS, end-of-line conversion) stores
  other objects than the files: its commits are not verified (fail closed).
- A run that took its Carpe Diem key from the environment, and a run of the
  code service, write an unsigned journal for now.
- The bundle that replays a run (C8.8) builds on this journal.

## Alternatives rejected

- **Sign each line.** Twice the work per event and a keychain use per line,
  for no fact a verifier checks better than through the chain.
- **The phone's approval key, or the account's identity key.** See point 4.
- **Store the diff or the files in the note.** The diff is git's, computed
  by the verifier; copying it into the note would let a forger make them
  agree.
- **Trust the key the note carries.** Then anyone could sign a note with
  their own key; the verifier trusts only keys it is given.
- **Synchronise the journal.** The mirror is the phone's view by decision
  (ADR-0130), and a journal of every run on the service would be a second
  record of a person's work for no reader.
- **Deduce an attestation from `x-carpe-route: tee`.** It is the operator's
  declaration of its route, not a receipt of this completion.
- **Bare SHA-256 prints of commands, messages and names** (the first
  version, before the security review of 2026-11-19). Anyone with a
  dictionary of likely commands or paths finds them again; a keyed print
  under a per-run secret kept on the device says the same to the chain and
  nothing to a dictionary.
- **Take the commit and the base of the diff from the note as they stand.**
  A note is data until it is verified: `--output=…` as a commit would be an
  option to git. Names reach git only after the note passed, exact, after
  `--end-of-options`.
