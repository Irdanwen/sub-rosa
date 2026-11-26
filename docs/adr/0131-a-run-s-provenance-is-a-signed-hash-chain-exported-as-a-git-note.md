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

## Addendum 2026-11-19: the format, complete, for a third party (second pass)

The audit of the first version (6.5/10) found that this ADR alone did not
let a third party write a verifier (20 of 62 tampered notes passed one
written from it), that a note could make the verifier print a verdict of
its own, that lines could be lost in silence, and that a run outside the
jail was called verified. Version 1 had shipped in no release, so it is
corrected in place rather than numbered 2: this section **supersedes point
3** ("Format, version 1") and amends points 2, 4, 6, 7 and 8 and the Cost.
A verifier written from this section alone is in the repository:
`scripts/provenance_verify.py` (standard library only, Ed25519 written out);
the gate runs it over the whole corpus and requires the app's verdict and
fault code on every note (`a_verifier_written_from_the_adr_alone_agrees_on_the_whole_corpus`:
87 notes, 0 divergence).

### The note

UTF-8, no byte order mark. The text `subrosa-provenance/1` and a line feed
(`\n`, never `\r\n`), then one journal line per text line, each ended by a
line feed, no empty line, the last a checkpoint. Lines are in seq order
from 1, all of one run.

### A line

The canonical JSON (below) of an object with exactly these seven members:

| member | form |
|---|---|
| `at` | the time the device wrote it, exactly `YYYY-MM-DDTHH:MM:SS.mmmZ` (24 characters, ASCII digits, UTC): a month 01 to 12, a day that exists in that month (leap years by the Gregorian rule), hours 00 to 23, minutes and seconds 00 to 59 (no leap second). Not ordered between lines: a clock may go back. |
| `body` | an object, of the type's closed form (below) |
| `prev` | 64 lowercase hex: the SHA-256 of the previous line's bytes, 64 zeros for seq 1 |
| `run` | the run id: 1 to 64 of `A-Z a-z 0-9 _ -`, the same on every line |
| `seq` | an integer, the line's place in the note (1, 2, …) |
| `type` | one of the twelve types below |
| `v` | the integer 1 |

A line's hash is the SHA-256 of its exact bytes, lowercase hex.

### Encoding (canonical JSON)

RFC 8785 restricted: no whitespace outside strings; an object's members
sorted by key, keys of `a-z 0-9 _` only (so byte order is JCS's order), no
key twice; a string writes `"` and `\` escaped, U+0008, U+0009, U+000A,
U+000C, U+000D as `\b \t \n \f \r`, any other code point under U+0020 as
`\u00xx` (lowercase hex), everything else as itself (no other escape, so a
lone surrogate cannot be written); numbers are integers from -(2^53 − 1) to
2^53 − 1 in decimal, no sign on zero, no leading zero, no fraction, no
exponent; `true`, `false`, `null`. A text is canonical when parsing it and
writing the value back gives the same bytes; any other line is refused.

### Forms

- **integer** (in a body): 0 to 2^53 − 1. A negative integer is refused.
- **hash**: 64 lowercase hex digits. **object name**: 40 or 64 lowercase
  hex digits (a git object; never abbreviated, upper case or an expression).
- **word**: 1 to 100 of `A-Z a-z 0-9 . _ - + :` (a model, a tool, an engine,
  a mode, a status, a decision): no space, no control, no direction mark.
- **text**: 1 to 200 printable ASCII characters (U+0020 to U+007E).
- **path**: a folder-relative path: not empty, no `\`, no control character
  (U+0000 to U+001F, U+007F to U+009F), split on `/` into segments none of
  which is empty, `.` or `..`. Compared as **bytes**, never normalized
  (decided here, B6): the timeline names files as git lists them under
  `core.precomposeunicode` (NFC on a Mac), and a commit whose name is in
  another form (NFD committed elsewhere) does not match: not verified, fail
  closed (`names_are_compared_as_bytes_never_normalized`).
- `X?` below: `X` or `null`.

### Bodies (closed: a field more or less, or another form, is refused)

| type | fields |
|---|---|
| `run.started` | `attestation`: exactly `inference only, by the operator; this device's signature covers the rest`; `engine`, `mode`, `model`, `source`: word? (`source` is `app` or `cli` today) |
| `invocation` | `engine`, `mode`, `model`: word?; `resumed`, `sandboxed`: boolean |
| `run.status` | `cost_incomplete`: boolean; `cost_micro_usd`: integer?; `status`: word?; `turns`: integer |
| `tool.call` | `call_key`, `command_key`, `path_key`, `query_key`: hash?; `kind`, `tool`: word?; `ok`: boolean; `path`: path?; `path` and `path_key` not both set |
| `write` | `attribution`: one of `start tool background hand rewind`; `call_key`: hash?; `files`: an array of file entries; `step`: integer; `tool`: word?; `tree_key`: hash (a keyed print of the step's tree: a tree's name lists every file's object, so a bare one would give a dictionary their contents) |
| `approval` | `by`, `decision`, `kind`: word?; `command_key`, `request_key`, `rule_key`: hash?; `phase`: `requested` or `resolved` |
| `permission` | `judge`: `rules`, `hooks` or `engine`; `action`: `allow`, `deny` or `ask`; `by`: `policy`, `classifier` or null; `call_key`, `rule_key`: hash?; `tool`: word?; `trusted`: boolean? |
| `model.usage` | `cached_tokens`, `input_tokens`, `output_tokens`: integer; `cost_micro_usd`: integer?; `estimated`: boolean; `model`, `route_declared`: word?; `receipt`: exactly `{"reason": text, "status": "absent"}` |
| `error` | `code`: word?; `message_key`: hash?; `recoverable`: boolean |
| `sandbox` | `sandboxed`: boolean |
| `condensation` | `forgotten`: a non-empty array of integers ≥ 1, strictly ascending; `reason`: text |
| `checkpoint` | `alg`: `ed25519`; `base`: object name?; `before_run`: before-run entries; `commit`: object name?; `head`: hash; `key`: string; `kind`: `run_end` or `commit`; `lost`: integer; `opened`: openings; `prefix`: `""`, a path, or null; `signature`: string; `signed_seq`: integer |

A **file entry** (in `files`): exactly `mode`, `object_key`, `path`,
`path_key`, `state`, `uncertain` (boolean). Named by its path (`path`
set, `path_key` null) or by its keyed print alone (`path` null,
`path_key` a hash), exactly one. `state` `present`: `mode` one of `100644
100755 120000 160000` and `object_key` a hash; `absent` or `unknown`:
both null.

A **before-run entry**: exactly `mode`, `oid`, `path` (a path, in clear:
it is in the commit), `state`: `present` with `mode` as above and `oid` an
object name, or `absent` with both null.

An **opening**: exactly `path` (a path, in clear), `path_key` (hash?),
`salt` (hash?), `seq` (integer ≥ 1).

`before_run` and `opened` are each sorted by `path` (byte order), each path
once.

### What each field means, where it is checked

- **Prints.** `*_key` fields are HMAC-SHA256 under the run's 32-byte secret
  (kept on the device, `code_run_event_keys`) over `domain || 0x00 ||
  text`. A verifier never recomputes one.
- **Object commitments** (M6). A `write` line never holds a git object
  name: `object_key` is SHA-256 of the text `subrosa-provenance/1 object`,
  `\n`, the salt, `\n`, the mode, `\n`, the object name, the salt being 64
  lowercase hex the device derives per step and file (`HMAC(secret,
  "object" 0x00 step 0x00 path)`). A commit checkpoint opens, in `opened`,
  only the last recorded state of each file its diff changes: the write
  line's `seq` and the salt (null for an absent file). A content the run
  wrote and never committed, and every earlier state of a committed file,
  stay sealed: no git object name of theirs is in the note, so no
  dictionary of contents finds them (`an_uncommitted_content_leaves_no_object_name_in_the_note`).
- **A file named by its print** (M5). Its opening sets `path` (the
  commit's path, public with the commit) and `path_key` (the print the
  journal names it by, computed by the device from the commit's path under
  the run's secret). The verifier finds the file's last state by that
  print: a file whose name looks like a secret (`password_reset.rs`) is
  compared, never called a change the journal does not declare
  (`a_file_named_by_its_print_alone_is_recognized_when_committed`).
- **The jail** (M2). `sandbox` lines carry the run's sandbox mark, written
  by `runs::set_sandboxed` (the app at a runtime's launch, the CLI when it
  registers its run: processes the jailed agent cannot write to) when the
  mark is new or changes. The run **worked in the jail** when the journal
  has at least one `sandbox` line and every one says `true`.
- **Lost lines** (M3). `lost` is the number of the run's lines this
  process could not write before this checkpoint (a full queue, a task
  that fell, an append refused, a decision for a run it does not follow).
- **Decisions** (M4). `permission` lines: the code rules' answer (C3.1,
  with the folder's trust of C3.2, `trusted`), the project hooks' answer
  (C3.4), and each engine permission request with the answer it got
  (`engine`, `by: policy` when the run's standing policy answered an ask,
  `classifier` when the call was refused or let through before any rule).

### The checks, in order (the first fault is the verdict)

1. The note's shape (header, line feeds, no empty line): `malformed`.
2. Per line, in order: canonical, the seven members, `v` 1, `seq` an
   integer ≥ 1, `body` an object, `prev` a hash, `at` and `run` of their
   forms, `type` a string: `malformed`. The same run as line 1:
   `other_run`. `seq` = its place: `seq`. `prev` = the previous line's
   hash: `chain`. A known type: `type`. The body's closed form: `body`.
   A condensation's seqs each earlier than it, of a forgettable type
   (`tool.call`, `model.usage`, `error`), never forgotten twice:
   `condensation`. A checkpoint: `signed_seq` = its seq − 1 and `head` =
   its `prev`, not on seq 1, a `commit` checkpoint naming an object name
   and a string `prefix`, a `run_end` one with `commit`, `base`, `prefix`
   null and `before_run`, `opened` empty: `checkpoint`; its key (below):
   `bad_key`; its signature: `bad_signature`; the key trusted:
   `untrusted_key`; `lost` 0: `incomplete`.
3. The note ends on a checkpoint: `unsigned`.
4. Read from a commit: the last checkpoint names that commit: `commit`.
5. A `commit` checkpoint: the diff given (else `diff_not_compared`), from
   the checkpoint's `base` to its `commit`, and `base` the commit's
   **first parent** (null for a root commit) (B3): `commit`. A path both
   opened and in `before_run`: `before_run`. Then each change of the diff
   (`git diff-tree -r -z --no-renames --raw`): outside the folder `prefix`
   (the prefix, then `/`, then at least one byte): `undeclared_change`.
   Opened: its last state found by its path (or its print), the opening's
   `seq` that state's line: `opened`; an `unknown` state, or a state its
   salt does not open to the commit's mode and object (or not absent when
   the commit removes it): `undeclared_change`. In `before_run`: its mode
   and object, or its absence, the commit's: `undeclared_change`. Recorded
   by its path but not opened: `opened`. Anything else: `undeclared_change`
   ("a change the journal does not declare", never "human": the verifier
   cannot know who). Every `before_run` entry and every opening used:
   `before_run`, `opened`.
6. Verified. **`verified`** when the run worked in the jail;
   **`verified_outside_jail`** otherwise (a `sandbox` line says `false`, or
   none says anything).

### Ed25519, strict

The signed message is the bytes `subrosa-provenance/1 checkpoint\n`
followed by the canonical JSON of `{"body": <the checkpoint's body without
"signature">, "run", "seq": <the checkpoint's seq>, "v": 1}`. `key` and
`signature` are standard base64, padded, in their canonical spelling
(decoding and encoding again gives the same text), of 32 and 64 bytes
(else `bad_key`, `bad_signature`). Strict means: the key decodes as RFC
8032 5.1.3 says, its encoding canonical (`y` under 2^255 − 19, no sign bit
on a zero `x`: re-encoding the point gives the same bytes; else `bad_key`);
the key and `R` (the signature's first 32 bytes, a point that decodes)
not of small order ([8]P ≠ the identity); `S` (its last 32 bytes, little
endian) under the group's order L; and the cofactorless equation:
encode([S]B − [k]A) equals the signature's `R` bytes, k = SHA-512(R ‖ A ‖
message) mod L. What `ed25519-dalek`'s `verify_strict` does, plus the
key's canonical encoding (`a_key_of_a_non_canonical_encoding_is_refused`).
A library that accepts small-order keys (OpenSSL through `cryptography`
accepts the identity key) is not strict: the audit's `a15` is refused.

### What is shown (E1)

A fault's sentence never quotes what a note says before its signature
passed: a type, a field or a path of such a line is named by its place.
After, a path of the commit's diff is quoted. Everything the verifier
prints, and every text the run bar receives, goes through one escaper
(`format::shown`): every control character, every direction or invisible
format mark (U+061C, U+200B to U+200F, U+202A to U+202E, U+2060 to U+2069,
U+FEFF) and U+2028, U+2029 are written `\u{..}`. A refusal is one line that
starts `not verified:` and never reads "verified" after it (tested over the
whole corpus and the audit's `spoof.py`).

### The verdict and the run bar

`provenance verify` exits **0** verified, **4** verified outside the jail,
**1** not verified, and prints the run's engine, mode and models, the
number of decisions, and for an app run "Partial journal: the app's runs
record no tool call and no completion" (the run bar: "· partial journal").
The run bar says "Provenance: verified outside the jail" for the second,
never a bare "verified", and "· receipts absent" only when the journal has
completions. `subrosa-code provenance keys` prints this device's public keys
and fingerprints from `keys.json` (never opening the keychain), to hand to
a reviewer (B5).

### Trust, and what it does not cover (M2, B4)

The root of trust on the device is `<data>/code-provenance/keys.json`
and the database. No jail opens them: the kernel refuses a jailed agent to
read, append to, replace, remove or add beside `keys.json`, under the
app's three jails and the CLI's (`no_jail_writes_the_devices_provenance_keys`).
**Outside the jail this trust does not hold**: an agent with the person's
rights can add a key to `keys.json`, insert rows the next checkpoint will
sign, or drop the triggers. That is why such a run is never "verified"
bare. The triggers of 086 guard against the app's own bugs (an update, a
delete, a replace, an out-of-order or badly linked insert, an upsert of a
journaled run, recursive triggers: all refused, `essais/triggers.sh`); they
do not guard against a connection that writes the database: it can `DROP
TRIGGER`, or with `foreign_keys=OFF` delete the run, its orphans, and write
a new journal from seq 1, and `code_run_event_keys` has no trigger. A
signature is worth what the database was worth when it was signed. A note
copied to another machine is checked against the keys handed out of band
(`--key`, `--trusted`), never against the key it carries.

### Nothing lost in silence (M3)

The CLI's journal queue (and the app's, which now follows each run it
persists so the service's rules and hooks decisions reach it) is bounded
(4096 entries). An event that finds it full, an entry its task could not
write (no print key, an append refused), a task stopped before it handled
what it was given, and a decision for a run this process does not follow
are counted for the run; the next checkpoint carries the count, and a
count that is not zero makes the journal `incomplete`
(`a_fallen_journal_task_makes_the_journal_incomplete`: the audit's
14 events, `lost: 14`). The count is **durable** (the security review of
this pass): a loss is added to `code_run_event_losses` (migration 086)
wherever a database is at hand, and a process that follows a run writes a
row of `code_run_event_follows` before it queues anything and removes it
only once it settled (its in-memory losses added to the table first). A
checkpoint carries the losses the table holds, those of the sealing
process, and one per other process whose row still stands (it died before
it settled, or it still writes): a run whose follower died is sealed
`incomplete` by whichever process seals it next, its memory empty or not
(`a_run_sealed_by_another_process_after_its_follower_died_is_incomplete`).
A count that cannot be read is one loss. The price, accepted: a run still
followed when its process ended without settling (a crash, the app killed
mid-run) is never complete again. The one window left: decisions of a run
the app registered but whose persistence task never followed it wait in
memory and count as lost for that process only; such a run is never sealed
by that process.

### Cost, measured again (B2)

The CLI's timeline flush no longer reads a step's objects (a `git
ls-tree` of the shadow store) nor appends its line on the run's path: the
step is queued and the journal's task does both. Measured in a debug build
on a real shadow store (`what_a_step_costs_the_run`, 40 steps of two
files): **42 ms per step before, 1.4 µs per step now** on the run's path.
The rest, off the run's path (`what_a_line_costs`, 200 rounds, 500
appends to a file database): 0.27 µs per event to queue, 49 µs per body
(prints and hash), 0.51 ms per append, 0.75 ms per checkpoint with the key
held, 44 µs per line to verify. The CLI ends within 2 s of its work even
when a keychain prompt holds a blocking task (`Runtime::shutdown_timeout`,
B1; `the_cli_ends_while_a_blocking_task_still_waits`).

### Gate, again

87 notes: 79 tampered, all refused with the fault each was made to show
(the 62 of the first pass, adapted to the corrected form, and 17 new:
a time that is none, a day that does not exist, a word holding a terminal
escape, a negative integer, an integer past 2^53, lost lines, a
checkpoint that opens nothing, an older state or a file the diff does not
change, a salt changed after signing, a salt that opens nothing, a base
that is not the first parent, a bare tree, a bare object in a write, an
unknown judge, an unsigned type carrying a fake verdict, a small-order
key); 8 healthy, verified as the index says (`verified` or
`verified_outside_jail`). The binary gives the same verdicts and exit codes
(`tests/code_provenance_cli.rs`), and the reference verifier gives the same
verdict and code on all 87.

## Addendum 2026-11-20: a live follower is waited for, the escaper reads categories, a weak key is a bad key (third pass)

The counter-audit of the second pass (8.5/10) found that an honest run
became `incomplete` for good on two ordinary paths (N1), that the
escaper's tests used the escaper as their oracle (N2), and five low
points. This addendum changes four decisions of the 2026-11-19 one; where
they differ, this one holds.

### A follower alive is never counted dead (N1)

**Decision: a follower proves it is alive by holding a file lock.** Each
process that follows a run holds an exclusive lock (`File::try_lock`:
`flock` on a Unix, `LockFileEx` on Windows) on
`<data>/code-provenance-follows/<the first 40 hex digits of SHA-256(follower
mark, "\n", run id)>.lock`, beside the database and as far from a jailed
run as it (an in-memory database, a test's, keeps its locks in a folder of
its own process). The kernel releases the lock when the process ends,
however it ends. A heartbeat in the database was rejected: it needs a
threshold, it reads a sleeping Mac's app as dead, and a stopped process as
alive until the threshold; a pid was rejected for its reuse.

The order is fixed. Following: the lock, then the mark
(`code_run_event_follows`). Settling: the queue written, the process's
losses added to `code_run_event_losses`, the mark deleted, then the file
removed and the lock released. A loss that cannot be written keeps the
mark (N5: the process then releases its lock, and whoever seals next finds
a follower gone without accounting for its lines).

A process that seals reads the other marks of the run and, for each:

- its lock is held, or the lock cannot be read: **alive**;
- no one holds it (or its file is gone) and the mark still stands, and the
  file is the one it locked (same inode): **dead**;
- the mark is gone: it **settled** meanwhile, nothing to count.

While a follower is alive, the seal waits (at most 10 s,
`FOLLOWED_PATIENCE`), then **refuses**, code `code_provenance_followed`:
"This run is still followed by another process (the app, or a run of the
code CLI), which may still write its lines: nothing was sealed. Try again
once it has let the run go." Nothing is sealed and nothing is counted.
Each dead follower is one loss, and the checkpoint is `incomplete`. That
is the only way a follower makes a run incomplete: a process that died
without settling (a crash, `kill -9`, a power cut, or an exit that did not
settle within its bound).

Every ordinary end settles:

- the app's exit (`RunEvent::Exit`) and its relaunch for an update call
  `code::provenance::settle_on_exit()`: every run the app follows settled
  within 3 s (`EXIT_PATIENCE`);
- a run of the CLI already ends through its own stop path on SIGINT,
  SIGTERM and SIGHUP (the first signal stops the turn, the second the run
  at once; both reach `close_cli_run`, which settles):
  `a_run_stopped_by_a_signal_settles_its_journal` sends SIGTERM, then
  SIGINT, to a real CLI run in the middle of a turn and finds no mark and
  no loss.

The price, accepted: `subrosa-code provenance attach` is refused while the
app still follows the run (until the app lets it go, 10 min after its last
activity, or quits), and the app's export at a commit is refused (logged,
the commit has no note) while a CLI run follows the same run. A process
with the person's rights can hold a lock to make every seal wait (a
refusal, never a false verdict) or remove one (an `incomplete`, never a
false verdict); a run in the jail reaches neither `<data>` nor the
database. The sentence of the 2026-11-19 addendum "a run still followed
when its process ended without settling (a crash, the app killed mid-run)
is never complete again" stays true, and the app's normal quit is no longer
such an end.

Tests: the counter-audit's two cases, now `verified`
(`a_live_follower_makes_another_process_s_seal_wait_never_incomplete`,
`a_clean_quit_settles_its_runs_and_the_next_launch_seals_them_complete`);
across real processes, a child of the test binary following a run (`a_follower_in_another_process_is_waited_for_and_a_killed_one_is_counted`):
alive, the seal is refused; quit through `settle_on_exit`, the run seals
`verified`; killed by SIGKILL (the test's own child, its exact pid),
`incomplete`; what tells them apart
(`a_follower_is_alive_while_its_lock_is_held_and_dead_after`); the exit
hooks read in the sources
(`the_app_s_exit_and_relaunch_settle_the_runs_they_follow`).

### What is shown, exactly (N2, N3)

**The escaper reads general categories.** `format::shown` writes
`\u{<lowercase hex, no padding>}` for every character whose general
category is `Cc`, `Cf`, `Zl`, `Zp`, `Co` or `Cn` in **Unicode 17.0.0**
(the table of `unicode-properties` 0.1.4, `format::UNICODE_VERSION`), and
for every character of a closed list kept whatever a table says
(`format::INVISIBLE`): the Default Ignorable Code Points of
`DerivedCoreProperties.txt` (U+00AD, U+034F, U+061C, U+115F to U+1160,
U+17B4 to U+17B5, U+180B to U+180F, U+200B to U+200F, U+2060 to U+206F,
U+3164, U+FE00 to U+FE0F, U+FEFF, U+FFA0, U+1BCA0 to U+1BCA3, U+1D173 to
U+1D17A, U+E0000 to U+E0FFF: the soft hyphen, the hangul fillers, the
variation selectors and the tags among them), plus U+2028 to U+202E.
Anything else is shown as it is (letters with accents, CJK, emoji,
homoglyphs: a homoglyph is a letter, and is shown). A later table can only
show as a letter a point that was unassigned. The tests hold literal lists
written by hand, never the escaper's own answer: 100 code points escaped
(the C1 controls with CSI U+009B and NEL, the isolates U+2066 to U+2069,
the tags, the selectors, private use, unassigned, non-characters) and
texts that pass (`the_escaper_escapes_exactly_the_code_points_listed_by_hand`).

**The verdict's form.** `provenance verify` prints one line on stdout and
nothing on stderr. Accepted, it starts `verified: ` (exit 0) or `verified
outside the jail: ` (exit 4). Refused, it is exactly `not verified:
<where>: <sentence> [<code>]` (exit 1): `<where>` is `the note`, `line N`
or `line N (seq S)`, `<code>` one of the closed list above, the last thing
on the line. A refusal never starts with `verified`. A name the sentence
cites (a path of the commit's diff or of the signed journal, a file the CLI
could not read, a key's label in `provenance keys`) comes after the
verdict, between double quotes, written by `format::quoted`: a backslash
and a double quote inside it are written `\\` and `\"`, then every
character the escaper escapes is written `\u{..}`. So a name may hold the
word "verified" or a bracket: it stays inside its quotes, and a reader
takes the verdict from the line's first words and the code from its last
brackets. What a note says before its signature passed is never cited.
This replaces "never reads "verified" after it" of the 2026-11-19
addendum, which a quoted name could make false. The counter-audit's
`e1_paths.py` is in the suite
(`a_hostile_name_after_the_signature_is_quoted_escaped_and_never_a_verdict`,
17 names, each expected citation written by hand).

### For a third party (N4)

- The `path` of an **opening** and of a **before-run entry** is relative to
  the run's folder, like a file entry's: the checkpoint's `prefix` is that
  folder relative to the repository's top, and the diff's path is
  `prefix + "/" + path` (`path` alone when `prefix` is `""`).
- **A key of small order is `bad_key`**: the key must be 32 bytes, the
  canonical encoding of a point, and not of small order ([8]A ≠ the
  identity: the identity and the seven other points of small order are
  refused as keys, before any signature is read). `bad_signature` is the
  signature's own faults: not 64 bytes, `R` not a point or of small order,
  `S` ≥ L, the equation false. The binary (`VerifyingKey::is_weak`) and
  `scripts/provenance_verify.py` give `bad_key` for the corpus's
  `bad-79-weak-key` and the audit's `a15`.

### The losses and the follows in the database (N6)

Migration 086 (not shipped before this pass; its statements are all `IF
NOT EXISTS`, and a library that took an earlier form replays it, its
checksum changed: `a_library_with_the_first_086_takes_the_new_tables_and_triggers`)
now refuses: an update that lowers a run's `lost` or moves it to another
run, a delete of a run's losses while the run stands, an insert over a
row (an upsert or an `INSERT OR REPLACE`, whose conflict would remove the
row without the delete trigger), and any update of a follow mark
(`a_run_s_losses_never_decrease`). The app adds a loss by an update, and
inserts only the first. A follow mark's delete is not guarded: it is what
settling does, and no trigger can tell it from a connection that removes
it. **Threat model**, added to the 2026-11-19 one: like
`code_run_event_keys`, the tables `code_run_event_losses` and
`code_run_event_follows` guard against the app's own bugs, not against a
connection that writes the database: it can drop their triggers, lower a
count, or remove a dead follower's mark, and the next seal reads the run
complete. A signature is worth what the database was worth.

### The rest

- **Merge commits** (N5): the base of a merge is its first parent,
  tested on a real merge (`the_base_of_a_merge_commit_is_its_first_parent`).
- **`provenance attach` and the keychain** (B1): it waits at most 60 s
  (`ATTACH_KEY_PATIENCE`, a prompt the person may have to answer), then
  says "The keychain did not answer within 60 s: nothing was attached",
  exit 1 (`attach_gives_up_on_a_keychain_that_does_not_answer`).

## Addendum 2026-11-21: one folder for every process, a commit never waits for its note, a volume without locks is refused (finishing pass)

The counter-audit of the third pass (9.5/10, no medium or high fault)
left six low points (D1 to D6). This addendum records what changed; the
2026-11-20 decisions stand.

### The data folder is canonical before anything uses it (D1)

A relative `--data-dir` put each process's follow locks in a folder of its
own, so a live follower in another process was counted dead and its run
read `incomplete` for good. Three layers now name one folder:

- the CLI makes every `--data-dir` absolute when it parses it
  (`cli::args::data_folder`), against the folder the command runs in;
- `runs::open_pool` creates the folder and opens its **canonical** path
  (links resolved), so two processes that name one folder differently open
  one file;
- the follow folder is named by the **canonical path of the database
  file** (`journal::follow_dir`), whatever name the pool was opened by: the
  app's pool and the CLI's meet there. An in-memory database keeps a
  folder of its own process; the in-memory names are a closed list,
  exactly `:memory:` and sqlx's `file:sqlx-in-memory-<number>`
  (`journal::in_memory`). A database file that cannot be found has no
  folder: no lock is taken (one loss) and another process's mark reads
  alive (a wait, then a refusal).

Tests: the counter-audit's case across real processes
(`audit3_a_relative_data_dir_keeps_a_live_follower_alive`), a relative and
a linked folder opening one file
(`a_data_folder_opens_its_canonical_file_however_it_is_named`,
`the_follow_folder_is_named_by_the_canonical_database`), the closed list
(`only_sqlx_s_own_names_are_in_memory`), every `--data-dir` absolute
(`every_data_dir_is_absolute_once_parsed`).

### A commit made from the app never waits for its note (D2)

The git panel's commit waited for its export, which waited up to 10 s for
a run of the CLI that followed the same run, then left the commit without
a note and said nothing. Now the commit returns at once, and its note is
written by a task of its own (`provenance::commit_note`). While the task
runs, the run bar says "writing the commit's note"; when the note is not
written, it says "commit without a note" and why (a run of the code CLI
still follows this run, and `subrosa-code provenance attach <run>
<commit>` writes the note once it ends; the data folder takes no lock; or
it could not be written), in the six languages. Rust tells the bar
(`subrosa://code-provenance`) when the task ends; the bar never reads on a
timer. What came of a note is kept in this process only, for the chat's
last commit: it is a status, not work (nothing is re-driven from it), and
a relaunch reads the journal as it stands
(`a_commit_s_note_is_written_beside_it_and_a_refusal_is_said`,
`an_earlier_commit_s_note_never_writes_over_a_later_one`,
`the_app_s_commit_never_waits_for_its_note`).

### A data folder that takes no file lock is refused (D3)

On a volume that takes no lock (a network share mounted without locks,
some synced folders), a follower's lock cannot say it is alive: every run
would read `incomplete`, and a dead follower's mark alive for ever (every
seal refused). **Decision: such a folder follows and seals nothing, and
says why.** Once per process and folder, the app and the CLI take a lock
on a probe file of the follow folder and a second one on the same file
from another descriptor: the folder takes locks only when the first is
held and the second refused as held (`journal::exclusive`). Otherwise:

- a run is refused at its launch, before its row is written: the CLI's
  timeline start and its run's row (`register`, `attach_engine`), the
  app's start and its following again (`start_app_run`, `ensure_live`),
  and `provenance attach`;
- every seal is refused, code `code_provenance_no_locks`: "This data
  folder does not take file locks (a network or synced volume, for one),
  so a process that follows a run cannot be told from one that died:
  nothing was followed or sealed. Use a data folder on this computer's own
  disk." (translated, as the run bar's reason `no_locks`).

A run that went on without a journal was rejected: it would read "no
journal", indistinguishable from a run of before the journal, and its
lines written outside the queue (its start, its steps) would make a
journal that misses the rest. The probe could not be tried on a real
volume without locks here (mounting one touches the system); the decision
is tested by its parts: the verdict's table
(`locks_hold_only_when_the_second_is_refused`), a local folder taking
locks, and a folder said lockless refusing the run at its launch and every
seal (`a_data_folder_without_locks_refuses_the_run_at_its_launch`,
`a_folder_without_locks_seals_nothing_and_says_why`,
`every_launch_asks_the_folder_before_the_run_s_row`). The default data
folder is local (`~/Library/Application Support/...`, which iCloud does
not synchronise); a folder in iCloud Drive is local APFS and takes locks,
though a database has nothing to do in a synchronised folder.

### The rest

- **The run bar after a crash** (D4): "This device lost lines of the
  journal" became "Some lines of this journal are not accounted for (lost,
  or followed by a process that stopped without settling): it is
  incomplete." After a SIGKILL nothing need be lost: the lines are not
  accounted for.
- **086** (D5), not shipped yet, extended: `CHECK (typeof(lost) =
  'integer')` on `code_run_event_losses` (SQLite orders a TEXT above every
  INTEGER, so `lost = 'zéro'` passed the other checks), and the same rule
  as two triggers for a table an earlier form made, which a CHECK cannot
  be added to; a follow mark that stands is never written over (`INSERT
  OR REPLACE` rewrote its `since`), so the app inserts a mark once and a
  mark it left standing is a loss. The earlier forms v0, v1 and v2 are
  kept in `src-tauri/src/code/provenance/fixtures/` and replayed in the
  suite (`a_library_with_an_earlier_086_replays_this_one_and_keeps_its_losses`).
- **The mechanism's bounds** (D6), each held by a test: a tool the
  follower starts never inherits its lock (`FD_CLOEXEC`, set by the
  standard library at open: `a_tool_the_follower_starts_does_not_keep_the_run_alive`);
  a seal waits for a live follower, and one that settles during the wait
  lets it pass, complete (`a_follower_that_settles_during_the_wait_lets_the_seal_pass`);
  the app's exit waits, within `EXIT_PATIENCE`, for a writer that still
  has lines in its queue (`the_app_s_exit_waits_for_a_writer_with_lines_in_its_queue`).

## Addendum 2026-11-26: the auto mode's judge writes `permission` lines (merge with C8.1)

- **Each decision of the auto mode's judge about a call is a `permission`
  line of the run's journal**, judge `auto` (lot C8.1, ADR-0141): `allow`
  and `deny` are the judge's, `ask` a call it handed to the person. A taint
  of the run, or the person lifting it, decides no call and has no line.
  The CLI and the app write it the same way: `code::auto::journal::write`
  calls `provenance::journal::auto_decided` directly, so no entry point can
  leave it unset (the seam `set_hook` that waited for C8.2 is gone).
- **Its body is the `permission` body and what the judge said**, closed
  like every body: `reason` (a text or null: the judge's short reason,
  masked as the judge's input is, in printable ASCII, at most 200 bytes),
  `why` (a word or null: why the person decides), `labels` (at most 32 of
  `user repo web agent other`), `findings` (at most 32 words: the scanner's
  pattern ids), `cost_micro_usd` (an integer), `estimated` (a boolean),
  `prompt_version` (a word or null); `by` is null, `call_key` and
  `rule_key` null. Never the action's text nor the context's: those may
  hold what masking missed, and they stay in neither journal.
- **The format stays version 1.** Version 1 had shipped in no release: no
  verifier in the wild reads it. A verifier of C8.2's first state refuses a
  journal with an auto line (a judge it does not know), which is the
  format's rule (fail closed), not a silent pass. Both verifiers (the
  app's, and `scripts/provenance_verify.py` written from this ADR) take the
  auto body only for judge `auto`, and the `permission` body of version 1
  for the three others; the corpus has a healthy note with two auto lines
  and three refused ones (the action's text carried, the auto fields on
  another judge, a label no version knows).
