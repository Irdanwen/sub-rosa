---
status: accepted
date: 2026-11-27
---

# ADR-0144: The code wiki is read like a long transcript and kept sealed on the device

Lot C8.3 of the code plan (idea 2, "the private code wiki", and Aider's
repository map, which "enters only if the bench justifies it"). Builds on
[ADR-0027](0027-long-form-summaries-are-a-fork-side-map-reduce-over-turns.md)
(the long-form summary's map-reduce),
[ADR-0046](0046-semantic-retrieval-embeds-passages-and-is-a-setting.md)
(passages, BGE-M3, RRF),
[ADR-0008](0008-studio-media-proxy-in-tauri.md) (the direct call),
[ADR-0126](0126-code-rules-judge-each-command-and-ask-what-they-cannot-read.md)
(the secret files of lot C3.5),
[ADR-0131](0131-a-run-s-provenance-is-a-signed-hash-chain-exported-as-a-git-note.md)
(a device key in the keychain),
[ADR-0141](0141-the-auto-mode-judge-answers-only-what-the-rules-leave-to-the-person.md)
(trust labels) and
[ADR-0140](0140-the-jail-writes-nothing-read-outside-it.md) (the jail). No
migration: number 090 stays unused.

## Context

An agent that lands in a repository it does not know spends its first turns
listing folders and reading files one by one, and a person who wants to
know "where is X done" asks the same agent. Hosted tools answer this with a
wiki of the repository written by a model on their servers. Sub Rosa can
offer it for a private repository only if the code never leaves for a model
outside a TEE, the wiki stays on the device, and what it says can be checked
against the code: a model's reading of a file is a claim, and a stale claim
about code is worse than none.

## Decision

1. **The reading is the long-form summary's map-reduce, over files**
   (`src-tauri/src/code/wiki/read.rs`). One map call per file (a long file
   in parts that end where a passage ends), its lines numbered; the page is
   a summary and facts, each fact ending with the number of the line that
   shows it. Then a reduce per folder (its files' pages) and one for the
   architecture, which carries the "to do X" sentences. The app owns the
   line as it owns the clock of a chapter: a number outside what the call was
   shown drops the fact, and a reduce may only copy a source it was given.
   Fork-side, nothing in `june-api/`; the prompts are
   `code/wiki/prompts.rs` (`code-wiki-v1`).

2. **The index is hybrid and fused by RRF** (`index.rs`). Passages of at
   most 48 lines, cut before a definition (`structure::symbols`) or at a
   blank line near their end, and the pages' sentences, ranked by BM25 over
   words that count an identifier whole and by its parts, and by BGE-M3
   cosine through the direct `/embeddings` call (ADR-0008's pattern, never
   the sidecar), fused with `k = 60`. Without vectors the keywords answer.

3. **Fingerprints.** Each file's SHA-256 is kept with the hash its passages
   were cut from and the hash its page was read from: a reading reads, and
   an answer cuts and embeds, only what changed; a folder's page is written
   again only when one of its files' pages changed, the architecture only
   when a folder's did; a file gone takes its page and passages. A wiki older
   than its files is **stale** and every answer and the dock say so, naming
   the files. **Every citation is checked when it is read**: it keeps the
   hash of its line, and holds, moved (shown at its new line) or is gone (the
   sentence is not given to the model and is counted in the note).

4. **`code_wiki_ask`**, one tool of the `subrosa_code` MCP server (route
   `/structure/wiki/ask` of the code service, on the token's folder, never
   one the request names), and the dock's **Wiki** tab for the person (one
   command, `code_wiki`: status, read, ask, forget). An answer names its
   sources as `path:line`, each checked against the file now and marked when
   the model was not shown that line. A question never starts a reading:
   the reading costs, and is the person's gesture, after the estimate; an
   answer only brings the index up to date (at most 1 024 texts embedded per
   question).

   **The window names its chat, never a folder.** `code_wiki` takes the
   chat's session (a request that names a folder is refused, the request's
   fields a closed list): the folder is the one the chat's code run was
   granted, validated again as every command of the mode validates it
   (`hermes_working_dir::validate_working_dir_at`: absolute, not a whole
   disk, no system folder, no credential store, not the app's data).

   **An agent's question is its run's, named by the caller, never guessed.**
   The MCP server knows its folder, not its session, so the runtime's
   plugin opens the call's **window** before the call (`/wiki/open`, with
   its own token: the spawn, and the session lineage the runtime reports)
   and closes it after; the service names the run following that session
   (`guard::run_following`), and the ticket of the MCP server carries the
   same spawn. A window is keyed by the spawn (read by the service from the
   plugin's token) and the call: one runtime's call ids never reach
   another's, an open key is never reopened nor overwritten, a spawn holds
   at most 32 open at once (its bound blocks no other), and a spawn whose
   runtime ended holds none: its process is looked at when a window opens
   and again when the question acts, outside the service's locks, on a
   blocking thread (`ps` blocks), and a look that does not finish refuses. A question is charged to the one run of its
   spawn's open windows: no window, windows of two runs at once, or a run without a
   guard, and the question is refused, never charged to a folder's last
   run nor let through under a per-question cap alone. Before any paid
   work the question **holds** its cost on that run's guard, atomically
   (`RunGuard::try_reserve_side`: at most $0.03 or what is left, at least
   the $0.006 an answer may cost, else refused), so questions asked
   together never pass on one remainder; then it **settles**: the real cost
   counted first (an app run's spending, a CLI run's process ledger, which
   its guard reads), the hold given back after, a failure included. The
   person's questions in the dock are the person's gesture, on their own
   path, without a run, under a written $0.05 for their vectors.

5. **An answer is the repository's text.** Its tool is labelled `repo` in
   the one table of trust labels (`src/lib/code/trust-sources.json`), so the
   auto mode never takes it as the person's word and nothing in it can
   approve or widen a permission (ADR-0141, decision 2); its JSON carries
   `trust: "repo"` and a note that says it, and the answering prompt says the
   sources are data.

6. **Never in it** (`source.rs`): three nets, any one of which keeps a file
   out of the wiki, its index and every call to a model: the council's broad
   list (already in the structural walk), the agent's precise list of lot
   C3.5 (`rules::secret_names`), and every path a rule naming `secret_file`
   marks, whatever its action. A key shape pasted in a plain file is masked
   line for line before any text leaves (`diagnostics::redact`).

7. **Sealed on the device** (`store.rs`, `key.rs`). One file per folder,
   named by a hash of its path, its JSON cut in parts each sealed with the
   account's envelope (AES-256-GCM, `account::crypto::seal_binary`), the
   additional data naming the folder, the part and the count, under a
   256-bit key of the device kept in the keychain (`app` and `cli`, as the
   provenance key, ADR-0131). It never syncs, so the vault's key is not
   used. A file that does not open is no wiki and is read again.

8. **The model is `e2ee-glm-5-3-flash`, in Carpe Diem's TEE, on `/v1`**
   (`code::auto::judge::endpoint` derives the rail from any base and never
   names `/router`), chosen by the short measure below. Its calls may
   write 6,000 tokens: these models reason before they write, and at 2,000
   a reply could hold no content at all (the gate's first attempt, below).

9. **The repository map does not enter the answers**
   (`REPO_MAP_IN_ANSWERS = false`, `code/wiki/map.rs`): its measured gain is
   inside the measure's own noise, and it was not measured on the bench.
   It stays as the measure's option (`subrosa-code wiki ask --map on|both`).

## Measure (2026-11-27, one paid pass, $0.88 of a $1.00 cap)

**The model, a short measure.** Three TEE candidates read
`pallets/itsdangerous` into a wiki and answered six calibration questions
that are not the gate's (`scripts/code-eval/wiki/calibration.jsonl`), read
by me:

| Candidate | Right | Reading | Billed (reading and answers) |
|---|---|---|---|
| `e2ee-glm-5-3-flash` | 6/6, every source a line it was shown | 358 s | $0.0325 |
| `e2ee-deepseek-v4-1-flash-1017` | 6/6 | 568 s | $0.0538 |
| `e2ee-qwen3-6-35b-a3b` | 1/6 (48 of 48 map passes and 5 answers held no content) | 139 s | $0.0582 |

GLM: as right, the fastest and the cheapest. (BGE-M3, shared: $0.0135.)

**The gate.** Three repositories in three languages, pinned by commit
(`go-chi/chi` v5.2.1 in Go, `pmndrs/zustand` v5.0.3 in TypeScript,
`pallets/itsdangerous` 2.2.0 in Python), twenty questions each, written
with their expected answer and the file that proves it before any measure
and committed first (`scripts/code-eval/wiki/questions.jsonl`, commit
e0935a2c7). Each repository read into its wiki by `subrosa-code wiki ask
--read`, then each question answered twice, the map off then on, through
the real path (`scripts/code-eval/wiki_gate.py`). The judge is a model of
another family, `e2ee-deepseek-v4-1-flash-1017`, strictly: right only when
the answer states the expected answer's essential facts and contradicts
none; a reply off its JSON shape is a wrong answer.

| | chi | zustand | itsdangerous | All |
|---|---|---|---|---|
| Judge, map off | 19/20 | 16/20 | 18/20 | **53/60 (88.3 %)** |
| Judge, map on | 20/20 | 17/20 | 20/20 | 57/60 (95.0 %) |
| After my reading of every contested answer, map off | 19/20 | 18/20 | 19/20 | 56/60 (93.3 %) |
| After my reading, map on | 20/20 | 18/20 | 20/20 | 58/60 (96.7 %) |

**The gate is met: 88.3 % right by the judge (the threshold is 80 %),
without the map.** The judge's replies held no verdict five times (four
map off, one map on), each counted wrong; I read those five and the five
answers it judged wrong: of the ten, four are right (`itsdangerous-11`,
`zustand-08` twice, `zustand-11`; on `zustand-08` the answer follows the
code more closely than the expected answer, which put a `Set` with the
ordered iterables when it has `entries()`), six wrong as judged (a
missing essential: `chi-10` calls the group's middleware stack fresh where
it is a copy; `itsdangerous-15` names two classes of the hierarchy without
their parents; `zustand-04` leaves out the server snapshot; `zustand-06`
the API on the hook; `zustand-17`, twice, that the extension must exist).
Of the judge's 110 right answers I read twelve, four a repository: all
right. Every answer cited lines it was shown; the wiki was read whole for
chi and zustand, with one folder page whose reply held no content on
itsdangerous.

**The map:** +4 answers by the judge, +2 after my reading, three of the
judge's four coming from its own unreadable replies on the map-off side:
not separable from the measure's noise on 60 questions, and the bench was
not run with it. It does not enter.

**The bench** (ADR-0122, `kimi-k2-7-code`, build mode, the tool available,
the wiki sealed with a key of the process alone): one task only before the
cap came near. `pytest-dev__pytest-7432` failed at its $0.25 budget
($0.2595, 58 tool calls) **without calling `code_wiki_ask`**; its earlier
runs in the lot C8.1 passes: 4 of 6 right, $0.016 to $0.12. One run does
not establish that the pass@1 does not fall: **that half of the gate is
not shown** (three more tasks, about $0.15, were not run under the cap).

**A real run of the agent's path** (the security review's point 2):
`subrosa-code run` with `kimi-k2-7-code` asked `code_wiki_ask` once on a
copy of itsdangerous; the call's window named the run, the run's metered
spending rose during the call by exactly the wiki's two ledger rows (GLM
$0.000855, BGE-M3 $0.002776), and the run ended at $0.014249, the ledger's
total for its models.

**What failed on the way, and why.** The gate's first attempt was stopped
after ten answers: at 2,000 tokens GLM's reasoning could use the whole
reply and leave no content (a probe at 2,000 and 6,000 tokens on the same
file: cut at 2,000, ended alone at 1,318), so map passes and answers came
back empty; fixed (6,000, a second try, the cost of a failed pass counted).
The judge's first run read no reply: curl's head is split on `\n\n` in
text mode, not `\r\n\r\n`.

Spend, by the ledger lines of my models in my windows: the model choice
$0.1580, the first attempt and the probe $0.0747, the answers $0.3578, the
judge $0.0193, the real run $0.0142, the bench $0.2595: **$0.8835**.

## Consequences

- A person can ask about a repository and see the lines that answer; the
  agent can ask first and read after.
- The cost of a reading is known before it starts (an estimate from the
  characters to read) and is the person's; a question costs one answer and
  the vectors of what changed.
- The wiki is as private as the repository it was read from: the same
  machine, sealed besides.

## Alternatives rejected

- **A hosted wiki.** The code would leave for a server Sub Rosa does not
  run.
- **Vectors alone, or keywords alone.** A paraphrase misses the keywords; a
  name misses the vectors (ADR-0046).
- **A question that reads the repository.** A tool call would spend minutes
  and dollars nobody approved.
- **Plain files beside the app's database (ADR-0039's choice for the
  database).** ADR-0039 stays: the database is not encrypted. The wiki is
  sealed because the plan asked for it and it is cheap here (one file, no
  migration, no SQLCipher); the protection is honest about its limit: code
  running as the person can ask the keychain for the key, exactly as it can
  read the repository itself.

## Addendum 2026-11-27: the counter-review's findings, second pass

The counter-review (6.5/10: no high, three medium, ten low) found two ways a
sensitive file reached a model and one way a citation pointed at the wrong
line in silence. Each fix below has a test that failed before it and a mutant
the lot's tests kill.

**One source for the marks (M1).** The wiki read the person's `secret_file`
marks at `<data>/code-rules.json`, the app's place; a CLI run's rules live in
`<data>/code-cli/code-rules.json`, so a file the person marked there entered
the wiki, its index and the answer the agent got. The wiki now knows no rules
file: its context asks the process who the person is
(`source::Person::of_process`: `rules::person_path()`, the file every rule
decision of that process reads, and the decision's home). `subrosa-code
wiki` names that file before it acts, as a CLI run's spawn would
(`rules::use_person_dir`, the half of `use_home` that names the file); the
app names its own if no runtime did yet. A process that cannot say reads
nothing (`code_wiki_no_rules`): the marks are never guessed.

**A secret is known by what it is (M2).** A hard link to `.env` under another
name entered. The wiki now opens each file through the folder's descriptors,
judges it as it is open (`fstat`: no name raced), and keeps out a file of
more than one name that is another name of a secret by lot C3.5's own rule,
extracted from the decision into one function both call
(`secret_index::secret_named_by`: a secret of the folder's index, or a file
of the home's credential folders), or of any file the wiki's nets keep out
(a mark, C3.5's names, the council's list). Those identities come from a
walk of their own, bounded (10 s, 200,000 entries), that skips nothing the
folder's walk skips: no ignore file, no depth cut, `.git` included, a link
never followed (an automatic security review of the first fix found that a
marked file in an ignored folder, or deeper than the folder's walk goes,
was never seen, so a hard link to it entered). Fail closed: when that walk
is cut or cannot read a folder, or the folder's index is unfinished, or
there is no home, every file of more than one name is out. Two names of a
file that is no secret still enter when everything was seen.

**A citation is never moved by a guess (M3).** A citation moved to the first
line of the file with the same text: one line inserted above a repeated
`return nil` sent it to another function, and a deleted one was "moved"
rather than gone. A citation now keeps its context: the hash of the innermost
definition around its line (tree-sitter, `cite::File::scope_at`) and of the
nearest lines with text above and below it. It holds where it was with its
whole context; it moves only to the one line elsewhere with the same text
that keeps the context (the same definition; where none is, the same lines
around); several such lines make it **ambiguous**, read as gone (the
sentence is not given) and counted; none, gone. The dock says each count in
six languages; the agent's note says it in English. The store's shape moved
to 2: a wiki of the first shape reads as not read and is read again.

**The low findings.**
- B1: the cost of an answer that fails (its question's vector, an empty
  billed reply) is counted on the run; a reply billed with no message is an
  empty reply that cost what it cost; a folder page whose reply held none is
  counted.
- B2: the sealing key is asked once, before anything is paid; a keychain that
  refuses it fails the reading or the question at no cost.
- B3: `status` never reads or writes a keychain: with the key this process
  already holds (`WikiKey::held`), the wiki itself; without it, a manifest
  beside the sealed file (`<id>.state`: page count, spending, a digest of
  each file's path and content, no name, no line). Someone who holds a file
  of the folder can confirm it was read, as the folder's id already lets them
  confirm the folder; nothing more.
- B4: one masker: what leaves goes through Auto's judge's
  (`code::auto::mask`), line for line (`mask_lines`: a private key block
  masked to its end, each line kept), so PEM blocks, `AKIA…` ids and
  passwords by where they stand are masked as the judge masks them.
- B5: `subrosa-code wiki` reads the person's settings (their base) as a run
  does.
- B6: the estimate counts the reasoning: 900 output tokens a file (was 400).
  On the gate's three readings it is now above what each cost: chi $0.0897 for $0.0704 (+27 %), zustand $0.1369 for $0.1219 (+12 %), itsdangerous $0.0420 for $0.0378 (+11 %); it was 9 to 27 % below. The characters are those the first estimate was computed from.
- B7: `code_wiki_ask` is offered only where the wiki is: the token's claim
  says whether this process answers it, the server lists and serves it only
  then (an ACP session has no wiki and no longer sees the tool); the app
  installs the wiki before its runtime spawns.
- B8 is lot C8.1's (the injection signal reads English only): left there.
- B9: the questions stay frozen; `questions.errata.md` corrects zustand-08's
  expected answer (a `Set` has `entries()`) and says chi-10 is arguable. The
  counts with and without the correction are there; the gate holds either way.
- B10: the bench below runs in Auto mode, the mode of lot C8.1's base.

**The tool's description** now says when to use it (before opening many
files to understand a repository, to find where something is done) and when
to skip it, without a rule in the soul or any prompt.

**Measure (second pass, $0.17 of a $0.25 cap).**
- *A real run of the CLI* (`subrosa-code run`, the real runtime and jail, a
  played model, the wiki's calls to a fake operator on loopback that keeps
  every body): a `secret_file` mark in `<data>/code-cli/code-rules.json`
  (a witness rule in the same file was applied, "from your settings"), a
  hard link to `.env` under `docs/notes.txt`, a private key block and an
  `AKIA…` id in `docs/setup.md`, plus the counter-review's other canaries:
  none is in the three bodies sent (two `/embeddings`, one
  `/chat/completions`), none in clear on disk; `code_wiki_ask` was offered
  and answered. Free. A mark at the app's place (`<data>/code-rules.json`)
  is not read by a CLI process, as no rule of that process reads it.
- *The bench in Auto mode* (`kimi-k2-7-code`, the tool with its new
  description, one invocation a task): flask-5014 right ($0.0542),
  term-fix-makefile wrong ($0.0262), term-sqlite-query wrong (its $0.08
  budget reached, $0.0857). **`code_wiki_ask` was called 0 times in 3
  runs.** The two failures are not the tool's: Auto's judge model,
  `e2ee-gpt-oss-120b-p`, is no longer in Carpe Diem's catalog and answered
  400 to every call (2 on makefile, 20 on sqlite, 3 on flask), so every
  judged action was asked of the person and refused headless (the Makefile
  edit, the sqlite queries). Lot C8.1's base for the same tasks in Auto:
  15/15, 13/14, 15/15. **The pass@1 with the tool is not shown in Auto
  today**, and the new description did not make the agent call it on these
  three tasks.

**The bench again, third pass (2026-11-28, $0.29 of a $0.40 cap).** After merging C8.1's judge (`e2ee-deepseek-v4-1-flash-1017`, 4713228ef), in Auto, `kimi-k2-7-code`, two invocations a task: flask-5014 2/2, term-fix-makefile 2/2, term-sqlite-query 2/2, so a pass@1 of 6/6 against C8.1's 15/15, 13/14 and 15/15 without the tool: it does not drop. **`code_wiki_ask` was offered (7 tools registered) and called 0 times in 6 runs.** The judge answered 34 actions in 42 requests (31 allowed, 1 denied, 2 timeouts asked of the person and refused headless, 8 hedges sent, none won); three earlier runs stopped on the provider's 429 before any billed call are not counted.

## Addendum 2026-11-28: rules instead of cases, fourth pass

The second counter-review (6.5/10) found that each fix of the second pass had
been got round: a citation moved in silence to the wrong line (M4), a trusted
project's mark was not read by `subrosa-code wiki` (M5), a rules file that
could not be read made every mark vanish without a word (B11), a hard link
made during a snapshot entered and the walk of the secrets' identities cost
seconds and fell silent when cut (B12, B13, B15, B16), and a reading the
store could not keep was paid every time (B14). Two passes had corrected
cases, and each correction was got round. This pass replaces the cases by
five rules, each held by a property over generated inputs (the audit's cases
entered as examples, red on f3d8b56c2) and by a mutant.

**A citation is valid only where its whole window is intact (M4).** The
window of a cited line is the line itself, the two lines above and the two
below it as they are written (the edge of the file counts as a line past
it), and the innermost definition around it (its kind, container and name).
A citation keeps the hash of that window and of its line's text. Read again,
it **holds** when the window is whole at its place, **moved** when it is
whole exactly once elsewhere; otherwise it is **ambiguous** (whole several
times elsewhere), **to review** (its line's text is still in the file, its
window nowhere) or **gone** (neither). Only the first two are given; the line
alone is never looked for. The audit's shapes all come out to review: an
unchanged line whose condition above changed, a line deleted next to its twin
in the same function, the line of one of two identical definitions. A
neighbour edited, inserted or removed within two lines makes a citation to
review until the file is read again: the rule trades sentences for
certainty, and a reading brings them back. The store's shape is 3: a wiki of
shape 2 is read again. Property: `m4_a_valid_citation_always_points_to_its_whole_window`
(240 generated files in Python and plain text, three generated edit sequences
each of insertions, deletions, duplicated ranges and changed neighbours,
every line cited) computes the window from this paragraph, not from the
module, and asserts every check equals the rule's.

**One function says the effective marks (M5).** `rules::effective::effective`
computes the rules of a folder (the defaults, the person's file, the
project's file when the person trusts the project as it is now) from a
`Scope`, the person's file and the trust answers beside it. A run's decision
(`rules::answer_in`, under `answer_trusting_with`) and the wiki's marks
(`rules::effective::secret_marks`) both call it. Where the two files are is
the folder a runtime's home sits in (`Scope::of_runtime_home`, what every
spawn names for its process), so the wiki of `subrosa-code wiki`
(`wiki::cli_scope`: `<data>/code-cli/`) and of the dock (`wiki::app_scope`:
`<data>/`) ask the files their runs read, with no runtime spawned. The wiki
reads no rules file itself. Test: the same trusted project's mark is held by
the run's decision, the CLI's wiki and the dock, in the CLI's layout and the
app's; before the trust, none of the three reads the project's file.

**A rules file that cannot be read stops the reading (B11).** When the
person's file or the trusted project's cannot be read (not JSON, refused by
the system, not a regular file read in full), or one of their rules is set
aside, `secret_marks` refuses and the wiki reads nothing: `status`, a reading
and a question answer `code_wiki_no_rules`, naming the file, and the line
when the parser knows it, in six languages. Nothing is ever read without the
marks.

**A file of several names never enters (B12, B13, B15, B16).** The number of
a file's names is asked of the descriptor the wiki reads it through
(`fstat`), right after it is opened and again after it is read; a file of
more than one is left out unread, whatever it is another name of, and the
status names it (`several_names`, at most 20, and their count; the dock says
"files with more than one name"). This removes the walk of the secrets'
identities of the second pass (`source::sensitive_ids`, `OtherNames`), its
bound of 10 s and 200,000 entries and its cost (2.7 to 3.7 s per snapshot on
a tree of 210,000 entries, at every status, reading and question), and the
wiki no longer calls lot C3.5's `secret_named_by`. The reason is the
finding itself: a rule that depends on a walk is got round by the walk (a
link made after it, a bound reached, a folder it cannot read); a rule that
depends on no walk is not. The price: an ordinary file of two names (a
deduplicated checkout, a hard-linked fixture) is left out, and said. Links
keep lot C3.5's rule (never followed). Elsewhere than unix the standard
library does not tell a file's names, so the rule is not applied there, as
C3.5's was not. Property: `b12_no_file_of_several_names_ever_enters` (40
generated trees of folders, files, hard links inside and out of the folder
and links, and hard links made while the snapshot runs, to the file being
opened or to one not opened yet): no file that shares its inode enters, each
one left out is said. The bench and the gate's repositories hold no file of
more than one name (`find -links +1`: 0 in chi, zustand, itsdangerous, click,
flask-5014, term-fix-makefile, term-sqlite-query), so the rule changes
neither and the gate is not replayed.

**The store before the spending (B14).** Before anything paid, after the
key, a reading and a question make a trial write of the wiki's state, beside
its place and renamed as a save is, then remove it (`store::probe`). When it
fails, they refuse with the place and the cause (`code_wiki_store_unwritable`)
and nothing is paid.

**Mutants (on the final code, a copy with its own target, the lot's 59
wiki tests as witnesses, green at the base).** All nine of the rules are
killed: the line looked for alone, a window found twice taken for valid,
"to review" counted valid, "to review" given to the answer, the trusted
project's marks ignored, an unreadable rules file read as empty, the number
of names read by the name before opening instead of the descriptor (killed
by the property alone, through a link made once the file is open), more than
one name admitted, and the trial write made after the spending. Of the
second counter-review's eight, five are killed as they now read (the symbol
left out of the window, the CLI's marks taken at the app's place in
`cli::prepare` and in `cli_scope`, `status` asking the keychain, an
ambiguous sentence given), and four have nothing left to mutate: the walk of
the secrets by the standard walker, an unreadable folder taken as seen, an
unfinished index of C3.5 ignored, and a file of two names admitted without a
home (a1, a5, a6, a7). Their branches are gone with the walk; what they
weakened is the one rule now, whose mutant (more than one name admitted) is
killed.

**No paid measure.** None was needed: the rules are proved by their
properties, examples and mutants, with played models.

## Addendum 2026-11-28: rules that guess nothing, fifth pass

**This corrects the fourth addendum, which said the citations closed (M3,
M4).** They were not. The third counter-review (7.0/10) showed that a window
can already be found twice when it is made: the line of one of two `cfg`
twins whose bodies are longer than a window, changed, was "moved" to the
other twin's line and given there; a deleted block that a twin slid into
"held" at its place; and a property following each line's origin through
generated edits found 129 of 50,718 valid citations pointing at another
line. The fourth pass's property could not see it, because its oracle was
the rule itself. Four passes had each corrected a shape of a line moving, and
each correction was got round by another shape. This pass stops chasing
shapes.

**A citation is valid only while its file has not changed (M6).** A citation
keeps the fingerprint of the whole file it was read from (`Cite::file`, the
SHA-256 of its bytes, the very fingerprint `FileState::hash` keeps and the
refresh compares). Read again, it **holds** while the file has that
fingerprint, is **to review** once it has another, and is **gone** once the
file left the snapshot. Only a citation that holds is given. No line is
looked for anywhere: "moved", "ambiguous" and the window are removed. The
price, said plainly: between two readings, any change to a file, even far
from the cited line, puts every sentence citing that file to review, and
those sentences are not given until the next reading reads that file again
(one map pass, by the refresh by fingerprints that already reads changed
files one by one). In exchange, no citation is ever false. Property:
`m6_a_valid_citation_points_at_its_own_line`, the audit's own, follows each
line's origin through 1,500 generated files in four languages (insertions,
deletions, copied ranges, blocks pasted twice, changed lines, swaps, moved
blocks) on a seed drawn at each launch and printed: no valid citation points
at another line of a changed file. A history that leaves the file byte for
byte as it was read (two equal lines swapped, a line deleted and written
again) is counted apart: no observer can tell it from no edit, and every
sentence of it holds. The third counter-review's tests (`audit3_m4_*`) are
now in the lot (`audit3_tests.rs`, adapted to the API only) and green. The
store's shape is 4: a wiki of shape 3 is read again, paid.

**A page is worth no more than its worst source (M7).** Every page keeps the
files it was written from with their fingerprints (`Page::sources`): a
file's page its file, a folder's page its files' pages' files, the
architecture its pages' files. A page one of whose sources changed is **to
review**: given, marked so to the model, and counted. A page one of whose
sources left the snapshot (removed, marked as a secret, of several names,
unreadable) is **withheld**: never given, to the person or to a model, in
its summary, its sentences or their vectors, and never fed to the
architecture, until a reading writes it again. The state counts both
(`review_pages`, `withheld_pages`), and `stale_count` includes them; the
manifest keeps, for each such page, the digests of its sources' paths and
fingerprints (never a name), so `status` without the key counts them too.
Test: a file read, then taken out in each of the four ways, then a question:
nothing of it goes to the model or to the embeddings, in clear or in a
summary; the next reading writes the pages again without it. The same
through the real CLI, with a fake operator that keeps every body (see the
pass's report).

**The store's trial write has a name of its own (M8).** `store::probe` writes
under `.<folder id>.<random>.probe`, beside the wiki, and needs no lock: it
runs before the folder's lock is taken. Trials made together (eight threads
let go at once, forty times, and eight questions of the person at once
through the real path) are all granted and leave nothing.

**The rules file has one strict shape (B17).** An object whose only field is
`rules`, each rule of the fields a rule has and no other
(`deny_unknown_fields`, a map required at the root). "No rules" is an absent
file or `{"rules": []}`, the shape the app writes, however spaced; `{}`, a
list at the root, a misspelt or extra field, and a link to nothing are files
that cannot be read: the wiki reads nothing (B11's rule), and the run sees
the file as set aside, as it sees any file it cannot read.

**The first save that fails stops the reading (B18).** A reading stops at
the first save that fails: no call is made after it, the calls under way
are dropped, what was paid is counted, and the reading returns
`code_wiki_not_kept` with the place and the cause, in six languages. A
question whose additions cannot be kept still gives the answer it paid for,
and its note says so. The trial write is the size the wiki is expected to
take (`store::expected_bytes`: what is kept now, or twice the folder's text
and 4 KiB a file, whichever is larger, and 64 KiB): a disk with room for a
trial and not for the wiki is refused before anything is paid. The price:
every reading and every question writes that many bytes once, then removes
them.

**What a rule left out is said where it is read (B19, B21).** The status, a
reading's output (`several_names`, `several_names_count`,
`project_rules_lapsed`, and a sentence on the CLI's stderr) and an answer's
note (what the agent reads) name the files of several names, and say when a
trusted project's own rules no longer count because it changed since the
trust (as the run computes it: the trust no longer holds).

**The number of a file's names on Windows (B20).** On Windows it is asked of
the open handle (`GetFileInformationByHandle`, `nNumberOfLinks`, through the
`windows` crate already depended on), with the same rule as unix; where it
cannot be asked at all, no file is read. The function compiles and passes
clippy for `x86_64-pc-windows-msvc` against `windows` 0.62.2; the whole
crate cannot be checked for that target on this Mac (`ring` needs a Windows
C compiler). The real trial waits for the Windows PC.

**The two questions of a file's names, tested (B22).** A test hook between
them (`source::BETWEEN_FSTATS`) makes a name only the second sees: the file
is left out. A FIFO of two names, filled by the test, is left out with its
bytes still in the pipe (its control, a FIFO of one name, is read and
emptied): "left out without being read" is now a test.

**Mutants (on the final code, a copy with its own target and no debug
information, the lot's 84 wiki tests as witnesses, green at the base of each
of the two passages).** All twenty are killed: a citation validated by its
line at its place instead of its file's fingerprint (in `cite` and in the
answer's context), a page given though a source left the snapshot,
`stale_count` blind to the pages written from files, a withheld page's
sentences sent to the embeddings (it survived once, because the test read
with vectors already made; the test now reads without, and it is killed), a
fixed name for the trial write, an unknown field accepted at the root of the
rules file or in a rule, a link to nothing read as an absent file, a reading
that goes on after a failed save, either question of a file's names alone,
a trusted project's fallen rules not said, a reading that does not name the
files of several names; and of the third counter-review's ten, the six that
still read as they did or moved only (the dock's scope without the trust
answers, an unreadable file read as empty, the project's file ignored, the
trial skipped for a question, the answer and the status silent about the
files of several names), and three that are now the pass's own (the
`fstat` before or after alone, the line alone at its place). The tenth (the
window narrowed to the line) has nothing left to mutate: the window is gone.
The witness `questions_asked_together_never_share_a_remainder` was green 100
times in 100.

**No paid measure.** None was needed: the rules are proved by their
properties, examples and mutants, and by the real CLI with a fake operator,
with played models.

## Addendum 2026-11-29: a wiki that holds on a large repository, sixth pass

The fourth counter-review (`_pilot/audit-c83/rapport-pass4.md`) found that
the wiki of a large repository could no longer be kept once complete (M9):
a realistic wiki of this repository's copy (3 981 files, 43.4 MiB of text)
took 143 MiB of JSON, past the 96 MiB the single sealed file held, and the
trial write, sized by an estimate that ignored the vectors, passed anyway,
so every question paid its vectors and its answer, kept nothing, took 34 s
and wrote 146 MiB. It found the trial write doubled every question's writes
(B23), four of its ten mutants alive in the lot (B24), and a file left out
for its bytes never said (B25).

**This corrects the fifth addendum.** It said "a disk with room for a trial
and not for the wiki is refused before anything is paid". That held for the
disk, not for the format: a wiki past the single file's bound was refused
only by the save, after the spending. With this pass, nothing has a format
bound the spending can reach: a part's bound and the folder's count are
asked before anything is paid, and the room is the disk's.

**Store shape 5: a sealed manifest and sealed parts (M9).** The wiki is
cut in parts, **one per file of the folder** (its state, its passages, its
page) and **one per page of a folder or of the architecture**: per file,
because a file is what a change touches, what a reading reads again, and
what a vector belongs to; a derived page on its own, because it is rewritten
when any of its files changes. Each part holds its JSON without a vector and
its vectors as a binary blob, little-endian `f32` (the pattern of
`memory/recall.rs`), sealed with the account's envelope under the wiki's
key, its additional data naming the folder, the part and the file it was
written to (a new name at every write: an older envelope of the same part, put
in the place of the one the manifest names, does not open, and nothing needs
hashing to tell it). The manifest (`<id>.wiki`) is sealed the same way and
names, for each part, its file, its size, the digest of its content (a part
whose content did not change is not written again), and its pages.

- **A save** writes only the parts whose content changed (by the digest of
  their plaintext), each beside its place and renamed, then the manifest,
  beside its place and renamed over the last, **last**; until that rename
  the wiki on disk is the last one, whole. A save that fails at any write
  removes the parts it wrote. The parts no manifest names any more go after
  it (and leftovers of a stopped save after an hour).
- **A manifest that names a part missing, of another size, of other bytes,
  or that does not open** says so: `damaged_parts` and `damaged_pages` in the
  state, a sentence in the note and the dock; those pages are to review,
  never given (they are not loaded at all), and the next reading reads
  their files again (paid, the file's part being gone). Without the key the
  status sees a part gone or of another size (the state beside the manifest
  lists each part's file and size); a part of the right size and other bytes
  only with the key.
- **An older shape is read again, and that reading is paid.** A wiki of
  shapes 1 to 4 (the single sealed file) does not open as a manifest: it is a
  wiki that is not there. The status says `older_shape`, and the dock that a
  reading rebuilds it and is paid.
- **The bounds, before anything is paid.** A part holds at most 6 MiB (one
  envelope; on this repository's copy the largest part written is 0.8 MiB).
  Its bound is known from the file alone (`store::chunk_bound`: at most one
  passage per 16 lines, each with its text and a vector of BGE-M3's
  dimension, and its page, whose sentences are now capped at 64 and whose
  text at what its calls may write; a file past the bound that way is cut,
  its definitions found, for its exact count): a file whose part would pass
  it (a 192 KiB file of one-letter lines takes 10.8 MiB) is refused, named,
  before any call, in the six languages. A folder of more files than the wiki reads (M = 4 000,
  `source::MAX_FILES`) is refused before any call, its count said ("this
  folder has N files the code wiki would read, and it reads at most M");
  the status says it without refusing. M is set on the measure below.

**The room, read, never written (B23).** The trial write of the wiki's size
is removed. Before anything is paid, the wiki loaded and its index brought
up to the snapshot (both free), the work's room is computed (`room_for`: the
parts it may change, those of files cut again, read again, or where its
vectors land, each at its bound, the folders' pages and the architecture for
a reading, and the manifests; twice for a reading, which saves several
times) and compared with the free space of the store's disk (`statfs` on
macOS, `statvfs` elsewhere, `GetDiskFreeSpaceExW` on Windows), and its
largest file with the process's `RLIMIT_FSIZE`. What can be told without the
wiki (the count, each part's bound, a store that can be written: an empty
file made and renamed under a name of its own, M8) is told before the
folder's lock. A save that fails still stops the reading (fifth pass). "A
full disk, nothing paid" is a test, with the free space read as 0; d8's new
form (the free space compared with something else than what is written) is
killed by a test that takes what a reading and a question leave on disk as
the oracle: the room asked is never less, a disk one byte short of it is
refused with nothing paid, and a disk with the room asked is not.

**What is left out for its bytes is said (B25).** A file larger than
192 KiB, not UTF-8, or holding a NUL is now `NotText`, not `Skipped`: the
status, a reading's output (`not_text`, `not_text_count`, a sentence on
stderr), an answer's note and the dock name it, as they name the files of
several names; a file read, then turned Latin-1, is named in the note and
its pages withheld.

**The audit's tests in the lot (B24).** The fourth counter-review's tests of
a big file changed far from its cited line (d1), a file at the top of the
folder marked after the reading (d2), the property of M7 with its own oracle,
and a reading of many files that stops at its first failed periodic save
(d4a) are in the lot as written (`audit4_tests.rs`).

**The measure (MEASURE_2026-11-29, the copy of this repository at b0edba342, no
call: a wiki as a full reading leaves it, every passage and sentence with a
1 024-dimension vector, then whole questions through the real path with a
played model).**

The wiki reads 3 978 files (3 994 found, the rest left out for their bytes
or their names), 43.3 MiB of text, 61 357 vectors. Built with the app's
crate and the crypto and JSON crates at `opt-level` 3 (the other
dependencies unoptimized), the fourth counter-review's tool on b0edba342 in
the same build beside it:

| | b0edba342 (shape 4) | shape 5 |
|---|---|---|
| The wiki kept | no: 143.1 MiB of JSON, refused by the format | yes: 305.7 MiB on disk in 4 058 parts, the largest 0.8 MiB (its bound asked before anything is paid: 3.3 MiB, under 6 MiB) |
| A question, nothing changed | 2.5 s, 145.6 MiB written (a trial of 97 MiB and a wiki it cannot keep), every vector paid again | 3.6 s, 3.2 MiB written (the manifest and the state), nothing paid again |
| A question after one file changed | as above | 3.5 s, 3.3 MiB written (that file's part and the manifests) |
| First save of the whole wiki | refused | 13.3 s (a synced write per part) |

The vectors are kept whole: `f32` takes four times the bytes of the one-byte
quantization of shape 4, hence most of the 305.7 MiB. A question's time goes
to ranking every passage by its words (1.7 s), loading the parts (0.7 s,
their opening 0.3 s), the snapshot (0.5 s) and the save (0.4 s). In a build
whose crate is unoptimized, opening the parts alone takes 31 s; a release
build of the same envelope opens the 306 MiB in 0.16 s. So M, the most files
the wiki reads, stays 4 000: the largest repository the measure covers
answers in under 4 s and writes only what changed.

**Mutants (on the final code, a copy with its own target and os-june without
debug information).** Two passages, the copy's own target (an APFS clone of the
shared one, removed after), `CARGO_BUILD_JOBS=2`, the barrier identical
before and after each, the lot's wiki tests as witnesses (101, then 102,
green at each base). The pass's nine: a part written again while the
manifest kept its old reference, a manifest written before its parts, an
older version of a part opened in its place (the envelope no longer naming
its file), a part missing or damaged not counted, the bounds asked after the
first vectors, the free space compared with 23 bytes, the free space read in
blocks rather than bytes, a file left out for its bytes not said: killed.
The room counted without the files cut again survived the first passage (the
test compared totals, and the parts' bounds are loose enough to hide one);
a test now holds the parts a question writes, by key, against those its room
counted, and it is killed. The fourth counter-review's ten: d1, d2 and d4a,
which lived in the fifth pass's lot, are killed by its tests now in the lot;
d2b, d3, d5, d6 and d7 killed; d4b killed by the test of the first failed save (its first run took its 1 200 s bound on a FIFO test of the third counter-review that made one writer for a file opened twice; the test now makes one for every opening, and d4b, run again, is killed in 137 s); d8, the trial written at
23 bytes, has nothing left to mutate (no trial is written) and is replaced by
the three forms above.

**No paid measure.** None was needed: the store's size, time and writes do
not depend on what a model writes, and the measure builds the wiki a reading
would leave.

## Addendum 2026-11-29: a wiki, one writer at a time, seventh pass

The fifth counter-review (`_pilot/audit-c83/rapport-pass5.md`) found the
store of shape 5 held under cuts, a full disk, another wiki's parts and its
bounds, and found two medium defects and five low ones. Two processes on one
wiki each saved over the other (M10): the only lock was a `tokio` mutex of
the process, so a question of the CLI waiting before its manifest named a
part a reading of the app had removed meanwhile, and the work of one was
paid again. The app and the CLI keep one key each, and the CLI writes by
default in the app's data folder, so each one's reading erased the other's
wiki, and the person paid the whole reading at every switch (M11; the first
four counter-reviews had missed it). A part damaged in place, of its right
size, was kept for ever, its digest unchanged (B26); a folder's page and the
architecture were counted at a fixed bound without their sources (B27); the
room a first reading asked was thirteen times what it writes, 4 059 MiB for
306 on this repository (B28); the state in clear confirmed a guessed path
and a known content, and listed the parts' sizes in the order of the paths
(B29); and five of its mutants lived in the lot (B30).

**One writer at a time, between processes (M10).** A load that leads to a
save (a reading, a question, `forget`), and that save, hold the wiki's lock
file, `<id>.lock` in the key's folder: an exclusive `flock` on Unix,
`LockFileEx` on Windows, both through `std::fs::File::try_lock`. It is taken
before the manifest is read, after `folder_lock` (which keeps serializing the
process's own tasks), and given back after the last save, when the file is
dropped or the process ends however it ends. A second process waits, at most
`LOCK_WAIT` (60 s: a question takes about 4 s on the largest repository
measured, a reading minutes, and a question behind a reading is better
refused, said, than left hanging), then is refused before anything is paid
(`code_wiki_busy`, in the six languages); it never works on a state it read
before the other's save. `status` takes no lock: a manifest is written whole
and renamed in place, so it reads one whole manifest. The lock file is never
removed (a lock file removed while another holds it open lets a third lock a
new one of the same name). The hour before an unnamed part is removed stays,
a second belt independent of the lock: on a file system whose `flock` is
local to one machine (some network homes), a writer elsewhere is not kept
out, and its fresh parts are not yet named.

**A folder per key (M11).** Every key keeps its wikis in
`<data>/code-wiki/k<16 hex>/`, named by an HMAC of the key (it tells nothing
of the key, and two keys never share one): the app's, the CLI's and a
process's ephemeral key never write in the same place, and a key never
opens, writes over nor removes a file of another key's folder. `status` and
`forget` never ask the keychain (B3): they find the folder by the key the
process holds, or by the name its program left beside (`<account>.owner`,
written at a save: it names a folder, never a key). A manifest of the key's
own folder that does not open (damaged, or a key made again by the keychain)
is left as it is: a reading and a question are refused before anything is
paid (`code_wiki_unopened`), the status and the dock say it, and only the
person's `forget` removes it. Wikis of the folder kept under another key are
counted (`other_wikis`) and said while this one is not read: they are left
as they are, and this one is read and paid for on its own. A wiki at the
older place (`<data>/code-wiki/<id>.wiki`, shapes 1 to 5) is never touched:
`older_shape` says it until this key's wiki is read. Store shape 6.

**A damaged part is written again (B26).** A part a load found missing or
damaged is marked to write again (`Wiki::rewrite`, its key and the file the
manifest named): the next save writes it even when what it holds did not
change, and the one after keeps it.

**Bounds counted on what is written (B27).** A folder's page and the
architecture are bounded by their sources (`store::page_bound`): each source
as written (its path as `serde_json` writes it, its fingerprint, the JSON's
marks), each sentence's citation with the longest of their paths, and the
text its calls may write. That last term, 8 bytes a token of `MAX_TOKENS`
per call, is the one part of a bound not counted from what is written: a
model's reply is not known before it is paid. A file's part counts a page
only when the file will have one (`read::needs_page`).

**The room is what is expected, with a margin written (B28).** What a
reading writes is known before anything is paid but for its pages: a file's
part is counted as it encodes now (`store::plain_sizes`) and a vector for
each one the work will embed there (twice the embedding limit for a reading,
which embeds before and after its pages); a page at its expected size,
sixteen sentences of 320 bytes each with its vector and a summary of 1.5 KiB
(`store::page_estimate`: twice the 8 sentences the measure's realistic wiki
holds, a quarter of the 64 a page may keep). A reading short of room stops at
its first save that fails and loses only the pages since its last one (fifth
pass, B18, tested), so the room asks what is expected, not the worst case;
a single part's bound is asked apart, against the 6 MiB a part holds and
`RLIMIT_FSIZE`. A reading is counted twice, and only a reading: a part is
written beside the version it replaces, which goes once the manifest moves,
and a reading writes each part several times (its passages' vectors, its
page, its sentences' vectors), so at its last save each part it changed is
on disk twice; a question saves once.

**The state in clear confirms no guess (B29).** The state beside the
manifest now holds counts and parts only: its version, its pages, what
reading cost, and each part's file, size and pages, in the order of the
files' names (random at every write), never the order of the paths. The
digests of each file's path and content are gone rather than keyed: whatever
`status` could compute from the state without the key, someone who reads
the folder could compute too, so a digest that only the key's holder can
check would be read by no one (the holder opens the wiki itself). The
consequence, for B3: without the key, `status` knows the pages and the parts,
never which file changed since; it says so (`standing_unknown`, the dock's
"what changed since the last reading is told once the wiki is opened"), and
claims nothing up to date. With the key held, nothing changes. The folder's
id is still a hash of its path: the status needs it to find the state, so a
guessed folder can still be confirmed by its name, as B3 said.

**The cause of a refusal for room** ("N MiB needed, M MiB free", and the
largest file's) goes through `tr!`, in the six languages.

**The tests (B30).** The lot's tests now kill e1 (every part on disk whole
when the manifest is written), e3 (4 000 files are not too many), e6 (a part
gone before a save is written again), e9 (the room of a reading covers its
peak), e12 (the free space is read where the store is), e13 (the fresh parts
of a writer without the lock are no leftovers), e15 (a part of another size
seen without the key) and t1 (one file left out for its bytes, in the dock).
M10's test runs two processes of the test binary on one wiki (A waits before
its manifest; a file changes; B starts and must not finish while A holds),
then asks that nothing is missing, lost or paid again.

**The measures (no call: the wikis are built, the model and the vectors
played).** On the copy of this repository at 209c6fac8 (3 980 files read
of 3 996 found), a wiki as a full reading leaves it, every passage and
eight sentences a page with a vector of BGE-M3's dimension, takes 302.9 MiB:
a first reading now asks 789.5 MiB of the disk (2.6 times, for a peak
of twice the wiki and pages expected at sixteen sentences), where 209c6fac8
asked 4 064.6 MiB (13.3 times). Its architecture page takes 494 590 bytes,
under its bound of 825 875 (209c6fac8 counted it at 380 032). A first
reading of six files whose pages take what a page is expected to take
(sixteen sentences, vectors of 1 024 dimensions) asked 1 607 700 bytes for a
peak of 893 347 on disk (1.8 times; 209c6fac8 asked 6 806 800, 7.6 times).

**The proof on the head.** Ten tests of this pass, in their form for
209c6fac8's interface, ran on a copy of 209c6fac8 with its own target:
ten red (`_pilot/p8-c83/pass7/head/`).

**Mutants (on the final code, a copy with its own target, os-june without
debug information).** Three passages, `CARGO_BUILD_JOBS=2`, the barrier
identical before and after each, the lot's 119 wiki tests as witnesses,
green at each base; the dock's four against its vitest. The pass's eight:
the lock of the process alone (killed by both M10 tests), the common path
(nine tests), a manifest that does not open written over, a damaged part
kept, a derived page's bound without its sources, the room counted at every
part's bound, the state's parts in the order of the paths, the cause of a
refusal left in English: killed. The fifth counter-review's fifteen (e1, e2,
e3, e4, e4b, e6, e9, e10, e12, e13, e15, t1 to t4): killed, each of the
eight it found alive or killed only by its own tests now by a test of the
lot. The fourth counter-review's d3, d4a, d4b, d5 and d6: killed. d7 (the
status without the key blind to a page withheld) has nothing left to
mutate: the state no longer names a file, so the status without the key
tells no page withheld (B29). 28 killed of 28 valid, one without object.

## Addendum 2026-11-30: the finish before the merge, eighth pass

The sixth counter-review (`_pilot/audit-c83/rapport-pass6.md`) rated the
seventh pass 9.1 of 10 with no medium or high defect and five low ones
(B31 to B35), and recommended closing after one small pass. This is that
pass. No decision of the earlier passes changes.

**Two tests for two mutants (B35, B34).** The lock of a wiki is held through
every write of a reading, its last save included, and of a question:
`b35_the_lock_is_held_through_every_write_of_a_reading_and_of_a_question`
hooks each write and asks for the lock from inside it, in the same process
(a second `flock` on a new descriptor is refused, as a second process's
would be). A lock given back before a reading's last save (n1b, which only
the auditor's tests killed) or before a question's (n1a) is a red test. The
wiki's own folder is not one of "the other wikis"
(`b34_the_wiki_itself_is_not_one_of_the_others`, n6, which lived): a key that
reads alone sees none, in the state, in an answer and when forgetting them.
Both are green on f742a29c7 by construction: they are there to kill mutants
that head did not.

**The state in clear keeps a block, not a size (B31).** `status` without the
key told each part's exact size, and the sizes confirmed a guessed file (same
path, same content, sealed by anyone's key weigh as many bytes): 3 of 6
guesses were confirmed, 0 of 7 decoys. The sizes are now rounded up to a
whole block of 4 KiB (`store::SIZE_BLOCK`, `store::block_up`), the state's
only trace of a part's size, and `Manifest::missing` compares the rounded
size of the file. Chosen over removing the size because `status` needs one:
a part gone or of another size is seen without the key (the fifth pass's e15).
The price, said: a part that changed by less than its block is no longer seen
without the key (it is seen at once with it, the digest being the key's); a
part that grew or shrank by a block or more still is. The directory listing
of the store still shows a file's size to whoever can read the directory: the
state in clear no longer adds to it.

**A margin for the worst case (B33).** On the worst page the store takes (64
sentences a page, 200 files, a reading) the room asked covered the store's
peak by 0.26 % (38 838 388 for 38 747 082: 0.24 % measured again on the
head), the margin of a rounding. The room asked now carries a written margin
of 12 % (`ROOM_MARGIN_PERCENT`): the 10 % the pilot set as a floor, for the
one term the room guesses (a model's text, bounded at 8 bytes a token), and
2 % for the blocks a disk rounds each file up to (1.3 % measured on the same
case). More would refuse a person who has the room: a first reading of this
repository asks 2.6 times the wiki it leaves, 2.92 times with the margin,
under the three times its test holds (884.9 MiB for a wiki of 303.4 MiB).
It is a ratchet: `b33_the_worst_case_has_a_margin_of_at_least_ten_percent`
holds the constant at 10 or more and the room over the measured peak of the
worst case by 10 %.

**Forgetting the other wikis, when the person asks (B32).** A key made again
leaves its old wiki in a folder nothing opens (7 KiB in the audit's trial,
about 3 MiB for a real repository), said by `status` but removed by nothing:
`forget` removes this key's own only. `subrosa-code wiki forget --dir DIR
--others` and the dock's "Forget the other wikis of this folder (N)" now
remove the wikis of this folder that other keys' folders keep (their
manifest, state and parts, as `forget` removes one), and nothing else: not
this key's wiki, not another key's wiki of another folder, not the older
place, not a program's pointer. It takes no keychain. A wiki another process
holds the lock of is left and counted (`busy`), never removed under its
writer. It is the person's gesture alone: no status, question, reading or
`forget` calls it (tested), the dock asks the state only until the click, and
the note says how (`To forget them, ask for it with ...`, in the six
languages) where it said that the other wikis are left as they are. The
command line says `{"forgot_others": N, "busy": M}`; the dock's action is
`forget_others`.

**The proof on the head.** The tests in their form for f742a29c7's interface
(`_pilot/p8-c83/pass8/head/`), in a copy of f742a29c7 with its own target:
B31 red (a part of 469 bytes told as is: "469 is not a block") and B33 red
(0.24 % over the peak, 10 % asked); B34 and B35 green, as said. B32's tests
have no head form: the function they test does not exist there.

**Mutants (on the final code 6ca38bf34, a copy with its own target, os-june
without debug information).** Two
passages (`CARGO_BUILD_JOBS=2`), the barrier identical by `cmp` before and
after each, the lot's 130 wiki tests as witnesses (green at each base), the
dock against its vitest (13 tests, green). The pass's sixteen: n1a (the lock
given back before a question's save), n1b (before a reading's last save),
n6 (the wiki itself among the others), b31a, b31b (the size exact, or exact
on one side only), b31c (a block of one byte), b31d (rounded down), b33a
(a margin of 5 %), b33b (none), b32a (`--others` forgets the key's own
too), b32b (a wiki being written is forgotten), b32c (forgetting its own
wiki forgets the others too), b32d (the status forgets the others), b32e
(the command line ignores `--others`), b32f (`--others` taken with any
action), b32g (the dock's action forgets the wiki itself), b32h (the way to
forget them left out of the note): killed, each by the test of its point
(n1b only by `b35_...`, n6 by `b34_...`). The dock's three (the button always
shown, the button forgetting the wiki itself, the others forgotten on load):
killed. 19 killed of 19 valid, no survivor, none invalid.

## Addendum 2026-12-01: forgetting the other wikis is safe by construction (ninth pass)

The confirmation of the eighth pass (`_pilot/audit-c83/rapport-pass7.md`)
found five low defects (B36 to B40), all in the code that erases. They are
closed by the shape of the code, not by more checks around it.

- **B36, nothing is erased through a link.** `store/forget.rs` opens the
  store's folder once and works by descriptor: `fstatat` with
  `AT_SYMLINK_NOFOLLOW` to look, `openat` with `O_NOFOLLOW | O_DIRECTORY` to
  open, `unlinkat` and `renameat` to remove, never a path built again. A key
  folder that is a link is left, counted and told. The folder opened must be
  the one listed (same device and inode), and is checked again under the
  wiki's lock. Two of the layers are redundant on purpose: a link listed as
  a link never reaches the open, and a link the listing missed is refused by
  `O_NOFOLLOW` (`ELOOP`) with the same result, "link". Hence two survivors
  of the single mutants, `m1d` (the listing does not refuse a link) and `m1e`
  (`fstatat` follows links): `m1e` is killed by a direct test of the listing
  (`layer_tests`), `m1d` is an argued equivalence (same result by the open's
  refusal; **corrected in the tenth pass below: the same safety, not the
  same count**) and the double mutants `m1ad`, `m1ae` (with `O_NOFOLLOW`
  removed too) are killed, which shows each layer is needed.
- **B37, no guess about whose wiki is whose.** Without a key held or a
  pointer to a folder that is there, `forget --others` and the dock refuse
  ("this program does not know which of the wikis is its own") and erase
  nothing.
- **B39, whole or not at all.** The manifest is renamed to
  `.forgetting-<id>` first (a wiki without a manifest is none), then the
  state and the parts go; a `.forgetting-*` left by a cut forgetting is
  finished by the next forgetting or status. The lock is taken in the folder
  already opened, so it never makes a key folder that is gone.
- **B40, erasing is the person's gesture.** The note the model reads no
  longer gives the command: it says the person can forget the other wikis
  from the dock. The dock asks first (a confirmation with how many wikis and
  how much space); the command line needs `--yes` or a yes typed at a
  terminal; the API refuses without `confirmed`.
- **B38.** The audit's tests for its two surviving mutants (`g1`, `g6`) are in
  the repository; `g9` (no in-process lock), judged near-equivalent by the
  audit, is killed by a test that holds the folder's lock.

**Measures.** 152 `code::wiki` tests green on the Mac. 33 Rust mutants and 5 for the dock, on a copy
with its own target: all killed except `m1d`, argued equivalent above. The
Windows build of this branch does not compile at all (errors in
`hermes_bridge/sandbox_profile*`, `code/cli/engine_run`, `acp/opencode`, none
in the wiki): the non-Unix variant of the store's `at` module, a plain
path-based fallback, is **not verified**.

## Addendum 2026-12-01: the end of the lot, a short mechanical pass (tenth pass)

The independent check of the ninth pass (`_pilot/audit-c83/rapport-pass8.md`,
9.4 of 10, no medium or high defect) asked for one short pass, then closing.
The code that erases was not audited again. Four low points:

- **`m1d` is not an equivalence.** The ninth pass wrote that a link the
  listing does not refuse is refused by the open (`O_NOFOLLOW`) "with the
  same result". For every link present since the listing that is true. It is
  not for a link listed and then replaced by a real folder before the open:
  with the listing's refusal the entry is counted as a link (`Linked`);
  without it the open succeeds on the new folder, which is not the entry
  listed, and the identity check says `Gone`. **Same safety (no file is
  touched either way), different count, in a narrow race.** The two layers
  are both kept, and a test tells them apart
  (`b44_a_link_listed_and_then_replaced_by_a_real_folder_is_counted_as_a_link`),
  which kills `m1d` (called `m1dx` by the audit). The sentence of
  `confirmed()` that the count told is "never more than what a forgetting
  removes" was wrong too (a wiki can appear between the question and the
  yes): it now says what is true, and `forgot_others` tells what went.
- **`h5`, a lock file that is a link.** The protection existed (`O_NOFOLLOW`
  on the `.lock`), no test guarded it. `b44_a_lock_file_that_is_a_link_is_never_followed`
  does, for a dangling link and for one to a file.
- **B41, the remains of a forgetting cut short under ANOTHER key.** They
  were neither counted nor offered: `others_found` counted manifests only,
  so the dock's button never showed for them, and only a new `forget
  --others` finished them. They now count with the wikis (a `.forgetting-*`
  mark beside the folder's id, or a wiki), their bytes included, so the
  status tells them and the dock offers the gesture. They are cleared by
  the same confirmed gesture as a wiki and never without it (a status
  finishes the program's own folder only). `Forgetting::Finished` says a
  forgetting only cleared remains; `forget_others` counts it among the
  `forgotten`, and the folder's own `forget` still answers `false` for it
  ("no wiki was kept").
- **B43, the old tests were not portable.** Tests that are Unix by nature
  (modes, FIFOs, `RLIMIT_FSIZE`, hard-link counts, inodes) are `cfg(unix)`;
  the macOS-only disk measure (`proc_pid_rusage`) is `cfg(target_os = "macos")`
  and no longer breaks Linux; the others are made portable (the separator of
  a key, a lock file another handle holds).

**Measures.** Clippy green in the default build and in `code-cli`, library
and tests (`--all-targets`). The mutants of this pass: see
`_pilot/p8-c83/rapport-fin.md`.

### Windows and the merge (lot C8.3 merged into the code plan, 2026-12-01)

- **Forgetting on Windows is safe in practice, not by construction.** The
  non-Unix variant of the store's `at` module works by path (no `openat`),
  and its identity check compares the kind only. What keeps it safe is a rule
  of the system: while the wiki's `.lock` is open in a key's folder, that
  folder cannot be renamed (`PermissionDenied`), and the renaming of the
  manifest, the clearing of the state and of the parts all come after the
  lock. What is not shown: the window between opening the folder and taking
  the lock (the worst case reasoned: an empty `.lock` made in the target of a
  link, nothing erased; the account that ran the test cannot cross a junction
  at all). The test that runs there
  (`b36_a_junction_in_place_of_another_keys_folder_is_left_and_counted`) shows
  a junction where a key's folder was is left, counted as a link, and what it
  points at untouched.
- **The number of names of a file is real on Windows.** The index of the
  secrets (`rules::secret_index`: `shared_id`, the identity and the link
  count of the walks) and the confined root's `link_count` ask an open handle
  (`GetFileInformationByHandle`), as the wiki's reading already did. A second
  name of a secret is seen there too, and the two Studio tests that waited
  for it (a hard link to a secret, and one made while the card waits) run on
  every system. A file whose handle cannot be opened counts for one name
  (fail open, rare: the handle asks attributes only and shares everything).
- **`secret_named_by`.** C8.3's primitive keeps the name; the boolean rule of
  C8.4 and C8.5 is `file_is_secret`, written on it.
