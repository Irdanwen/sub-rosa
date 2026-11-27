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

## Measure

(Filled below by the measured pass.)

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
