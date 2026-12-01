# ADR-0128: An external engine reaches Carpe Diem through a metered passthrough

Date: 2026-11-14. Status: accepted. Lot C4.2 of the Code plan (palier P4,
"egress, then external engines"). Builds on
[ADR-0008](0008-studio-media-proxy-in-tauri.md) (the fork calls Carpe Diem
directly, with the key it already holds),
[ADR-0027](0027-long-form-summaries-are-a-fork-side-map-reduce-over-turns.md)
(nothing in `june-api/`),
[ADR-0124](0124-the-code-timeline-observes-and-attributes-every-write-it-never-intercepts.md)
(the loopback code service, its tokens, its bounded ports, and the run
guards' budget of its 2026-10-31 addendum). Lot C4.3 (Claude Code through
ACP) is its first user. No migration.

## Context

The plan lets a person run a code task with an engine they installed
(Claude Code first). Claude Code speaks Anthropic's Messages API and reads
its address from `ANTHROPIC_BASE_URL`. Carpe Diem serves that API
(`/api/operator/v1/messages`), so the first idea was to point the engine at
it with the person's key. That idea was rejected in the plan's own review
("the Anthropic passthrough, underestimated"), and the reasons are the
decision:

- the engine would hold the `cdm_` key, in its environment and its
  settings, readable by every process it starts;
- the run budget would be blind: the app meters Hermes through its plugin,
  and an external engine reports to nobody;
- the egress ledger would never see the calls;
- a model the operator does not price, or does not list as text, would be
  billed (or refused) with no word from the app.

What Carpe Diem does on that route was measured with one real call on
2026-11-14 (`claude-haiku-5-5`, `max_tokens` 12, streamed, "Say hi.", 1 767
input and 6 output tokens, about $0.00008): `message_start` carries a usage
of zeros, `message_delta` the whole usage (cache reads and writes
included), `x-carpe-route: tee` and `x-carpe-available-credits` come in the
response's headers, no attestation receipt header. The operator adds its
own system prompt (1 767 input tokens for two words).

## Decision

1. **A fork-side route on the loopback.** `src-tauri/src/code/anthropic_passthrough.rs`
   serves `POST /v1/messages` (Anthropic's `?beta=true` query kept, nothing
   else) on `127.0.0.1`, a free port, at most 16 connections held, a thread
   and a runtime of its own, as the code service. It calls
   `<operator root>/v1/messages` directly with the key read from the
   keychain for each request (the ADR-0008 pattern), never through the
   sidecar: no route, prompt or line in `june-api/`. No managed Hermes
   patch either: Hermes does not use it.
2. **The run's token, never the key.** `open_run` issues a random token per
   run; the engine sends it as `Authorization: Bearer` (or `x-api-key`), and
   the run is read from the app's registry by that token, compared in
   constant time. No token, a wrong one, a closed run, or a request with
   `Origin` (a browser page): refused before the body is read. The key is
   attached to the upstream request only; no log line carries it (an
   operator message that would echo it was first masked by its prefix,
   which an audit showed too weak: the second addendum hands on no
   operator words at all). `Grant::engine_env` gives C4.3
   the engine's variables (base, token, models). The token travels in the
   engine's environment because Claude Code reads it there; it opens one
   run's budget on one loopback port, nothing else, and is refused once
   the run is closed (`close_run`, called by C4.3 where the engine's
   session ends; until C4.3, nothing closes a run).
3. **A closed list of models.** Only the operator's text models
   (`carpe_diem_type: text` in `/v1/models`) whose input and output prices
   `/pricing` publishes pass, compared exactly. Anything else is refused
   with `not_found_error`, never relayed. A list that cannot be read, or
   reads empty, refuses everything (`overloaded_error`, so the engine tries
   again later). The list is read again every 15 minutes.
   `ANTHROPIC_SMALL_FAST_MODEL` (and the newer `ANTHROPIC_DEFAULT_HAIKU_MODEL`)
   is the run's fast model, `claude-haiku-5-5` unless the run names another;
   a run opens only when both its models are on the list. The Opus and
   Sonnet aliases are set to the run's model, so a subagent never asks for
   a model the passthrough refuses.
4. **Counting as the answer passes.** The body goes byte for byte, so
   `cache_control` reaches the operator as written. The answer is relayed
   chunk by chunk (chunked encoding, so a cut upstream reaches the engine as
   an incomplete answer, not a short one) while a meter reads its frames
   without holding them: each usage field is the larger of `message_start`
   and `message_delta` (`input_tokens`, `output_tokens`,
   `cache_read_input_tokens`, `cache_creation_input_tokens`). An answer is
   metered only when it said it was over (`message_stop`), carried no error
   frame, and reported an output count and some input. Anything else (a
   cut, no usage, an error frame, a JSON answer over 8 MiB or not JSON) is
   counted at its **ceiling** (every request byte a token at the model's
   dearest input price, plus 8 192 tokens the operator may add, plus
   `max_tokens` at the output price), with a log line saying why. A refusal
   from the operator (any non-2xx) is not billed (carpe-diem-errors) and
   counts nothing; a request that never connected neither; any other
   transport failure counts its ceiling. Prices are the operator's: input,
   output, `cacheInputPrice` for a read (the input price without one),
   `cacheWritePrice` for a write (1.25 times the input without one, more
   than any write price the operator lists).
5. **The budget and the balance, before and during.** A run has a budget
   ($2.00 unless set, at most $100, the run guards' bounds); `set_budget`
   is the Rust side of the run bar's setting (C2.5). A request is refused
   (`billing_error`, 402, a sentence) when what was counted plus the running
   estimates of the answers in flight reach it. During a stream, the
   running estimate (the input `message_start` reported, else the request's
   bytes over four; the output from the characters generated) is checked on
   every chunk; crossing the budget ends the answer with an Anthropic error
   frame and a clean end of the body, and the answer counts its ceiling.
   Before each call, the balance (read through the app's rail-aware reading,
   at most a minute old, refreshed from `x-carpe-available-credits` on every
   answer) minus what was counted since and what is in flight must stay
   above the run's reserve ($0.50 unless set); a balance that cannot be read
   refuses.
6. **Errors the engine reads.** The operator's answers come back in
   Anthropic's shape: 400 `invalid_request_error` (its words at first; the
   second addendum replaces every operator sentence by the app's own), 401 and 403 `permission_error` (the app's key, never the
   engine's), 402 `billing_error`, 404 `not_found_error`, 413
   `request_too_large`, 429 `rate_limit_error` with its `retry-after`, 503
   `overloaded_error` (529, which Claude Code retries), any other 5xx
   `api_error`. A sentence a person may read goes through `tr!` (six
   languages).
7. **One egress row per call.** Host (the operator's), purpose
   `code run <run id>`, bytes each way, status, duration, model. The ledger
   has no token column (migration 021): the tokens of each call are in the
   run's `PassStats` (`cache_stats`) and in the call's log line, which names
   the host, the run, the bytes and every token count. The catalog, price
   and balance reads are rows of their own. Carpe Diem's host is already
   declared (`egress.rs`); the operator root is the person's base, so no
   host is added.

`cache_stats(run_id)` returns what the run counted: requests, refusals,
answers counted at their ceiling or cut for the budget, every token count,
the cache's hit ratio, the dollars spent and the budget.

## The gate: counting within 1 % of Carpe Diem's ledger

The P4 gate on this lot is that what the passthrough counts for a run is
within 1 % of what Carpe Diem's usage ledger bills for the same calls. The
real measure comes with C4.3, on the bench. The procedure:

1. Use a key no other process uses during the measure (a fresh key issued
   for the bench, or the app quit and the sidecar stopped), and note the
   time `t0` (UTC).
2. Open a run with a budget above the bench's cost, run the bench's tasks
   with Claude Code through the passthrough, close the run, and note `t1`.
   Keep `cache_stats(run_id)` and the number of egress rows whose purpose is
   `code run <run id>` and whose status is 200.
3. Read `GET <operator root>/buyer/usage?limit=200&offset=…` with the same
   key, every page, and keep the events whose `created_at` falls in
   `[t0, t1]`. Their count must equal the rows of step 2 (a difference is a
   call one side did not see: a failure of the gate, whatever the dollars
   say). Sum their `cost_usdc`.
4. The gate holds when `|spent_usd - Σ cost_usdc| / Σ cost_usdc ≤ 0.01`,
   with no answer counted at its ceiling (`ceiling_counted = 0`); a run
   with ceiling-counted answers is measured again, since the ceiling
   over-counts by design. The token counts are compared too:
   `input_tokens + cache_read_tokens + cache_creation_tokens` against
   `Σ prompt_tokens`, `output_tokens` against `Σ completion_tokens`.
5. The day's price `multiplier` changes at 00:00 UTC: a measure that
   crosses midnight is split at it, the price table read again on each side.

## Alternatives rejected

- **Point the engine at Carpe Diem with the key.** The four reasons above.
- **A route in the sidecar (`june-api`).** ADR-0027: every line there is a
  line the upstream sync merges again forever, and the sidecar has no notion
  of a run.
- **The code service's port.** Its connections are short JSON exchanges
  with a 4 MiB cap and its places are the plugins'; a minutes-long stream
  would hold one. A port of its own keeps a flood of one from delaying the
  other.
- **Buffering an answer to read its usage.** The engine shows tokens as they
  come; the meter reads lines as they pass, and only a usage frame is kept.
- **Trusting `message_delta` alone.** Anthropic itself puts the input in
  `message_start`; Carpe Diem puts it in the delta. The larger of the two,
  field by field, is right for both, since both counts only grow.
- **Counting a lost answer at zero, or at an estimate.** Either may
  under-count what the operator billed. The ceiling is meant not to; it
  can be one only once the body is reduced to a closed list (second and
  fourth addenda), and it still rests on the operator's own allowance
  (8 192 tokens of its prompt, 1 024 output tokens past `max_tokens`),
  measured on two calls, not proved.
- **A migration for a token column in the ledger.** The ledger is about
  shapes and hosts; the tokens are a run's figures and live with the run.
  If the person's ledger should show them, a later lot adds the column.

## Consequences

- Claude Code (C4.3) can run with `ANTHROPIC_BASE_URL` on the passthrough
  and no key; its spending is counted against the run budget and visible
  per run (how closely is the P4 gate, measured with C4.3).
- The operator's own system prompt is billed to every call (1 767 tokens
  measured): Carpe Diem's `/v1/messages` may accept
  `venice_parameters.include_venice_system_prompt: false`, unmeasured; the
  passthrough relays the body as written and does not add it.
- As first written, nothing was reserved ahead, and concurrent requests
  overspent together (an audit measured 4 to 10 times the budget): the
  first addendum reserves each request's ceiling before it is relayed.
- `count_tokens` is answered 404; Claude Code falls back to its own count.

## Addendum 2026-11-14: a request reserves its ceiling before it is relayed

A security review of the first commit found the budget failing open: a
request reserved nothing when it began (`0.0`) and was let through while
what was counted stayed under the budget, so eight concurrent requests all
passed and overspent together; the balance check had the same hole. The
decision's point 5 is replaced by this:

1. **The ceiling is reserved first.** Before anything is relayed, a request
   computes its ceiling (point 4: every request byte at the dearest input
   price, the operator's allowance, `max_tokens` at the output price) and
   reserves it under the run's lock: it is let through only when what was
   counted, plus every reservation in flight, plus its own ceiling stay
   within the budget. The same ceiling is reserved against the balance
   before the balance is checked, so the balance minus every reservation,
   this one included, must stay above the run's reserve.
2. **The reservation never falls while the answer can grow.** During a
   stream it is the larger of the ceiling and the running estimate (an
   answer longer than it said rises above its ceiling, and is cut when the
   run would pass its budget); it becomes the real cost only once the
   answer has ended, and is released only after that cost is counted, so
   no check ever sees neither. An answer whose usage is lost counts the
   larger of its ceiling and what it was seen to cost. This is stricter
   than letting the reservation fall toward the running estimate: a
   reservation lowered mid-stream would let a later request in while the
   first could still grow to its ceiling.
3. **`max_tokens` is never lowered; a request that does not fit is
   refused.** A request without `max_tokens` is refused (Anthropic requires
   it). One whose ceiling exceeds what the budget has left is refused with
   the budget sentence, streamed or not; a JSON answer, which cannot be
   cut halfway, is thus only relayed when its ceiling fits. Bounding
   `max_tokens` to the budget left was rejected: it rewrites the body
   (a `thinking.budget_tokens` must stay under `max_tokens`, so a second
   field would change), and an engine silently held to fewer tokens than
   it asked for stops on `max_tokens` and asks again, spending more for the
   same answer. The cost of this choice: the ceiling counts every request
   byte as a token, so a long context reserves several times what it
   costs, and a run near its budget refuses earlier than its spending
   alone would. The person raises the budget.
4. **A line too long to read still counts.** The SSE splitter drops a line
   longer than 64 KiB unread; its bytes are counted as generated characters
   from the moment it is known to be too long, so the running estimate
   never loses them.

Tests: eight concurrent requests with a budget for one (one passes, seven
refused, one relayed), a second request arriving while a first answer is
under way, a request without `max_tokens`, a JSON request whose
ceiling does not fit, a 200 000-character line. Mutants: the reservation at
zero, the comparison without the ceiling, the balance reservation at zero,
the reservation falling to the estimate, the long line uncounted, a lost
usage counted at the ceiling alone. Six mutants, six killed.

## Addendum 2026-11-14: what the audit found, closed by construction

An independent audit of the first commit scored it 6.4/10. Besides the
reservation (first addendum), it found the ceiling was no maximum, the
operator's words could carry the key back, prices could be stale, and a
slow or silent client could hold the service. Its 23 essays are now tests
(`anthropic_passthrough/audit_tests.rs`, each fault asserted gone). What
changes:

1. **The operator's cost is read where it says it.** Each answer's
   `x-carpe-cost-usdc-micro` counts when it is higher than the usage
   priced. Measured on 2026-11-14 with one non-streamed call
   (`claude-haiku-5-5`, `max_tokens` 5, about $0.00002): Carpe Diem sends
   no such header on `/v1/messages`, streamed or not, only
   `x-carpe-cached-tokens`, `x-carpe-cache-write-tokens` and
   `x-carpe-cache-saved-usdc-micro`. So today every answer is counted from
   its usage, and `PassStats.cost_unreported` says how many; a header that
   is there and unreadable counts the ceiling. The same call reported 16
   output tokens for a `max_tokens` of 5: the ceiling allows 1 024 output
   tokens past `max_tokens`.
2. **The body is a closed list.** Relayed fields: `model`, `messages`,
   `system`, `max_tokens`, `stream`, `temperature`, `top_p`, `top_k`,
   `stop_sequences`, `tools`, `tool_choice`, `metadata`, `thinking`
   (`cache_control` inside blocks untouched). Any other field
   (`venice_parameters`, `mcp_servers`, `container`, `service_tier`, a new
   one) is REMOVED, by name, and the removal logged without its value;
   a tool the operator runs itself (a `type` other than `custom`) is
   removed the same way; `anthropic-beta` keeps five named flags
   (`context-1m-*`, which doubles the input price, is dropped). A document
   or image read from an address or a stored file is REFUSED: removing it
   would change the request, and its tokens cannot be bounded from bytes.
   The rule: never a paid extra that is not counted. Removal rather than
   refusal for fields, so a harmless field an engine adds keeps it working;
   which fields Claude Code really sends is read in the log at C4.3's bench,
   and named here then. A one-hour cache (`ttl`) raises the ceiling and its
   writes are priced at twice the input (`cache_creation.ephemeral_1h_input_tokens`).
   The body is thus written again, not relayed byte for byte: its keys come
   out in sorted order, its content unchanged, `cache_control` included.
3. **Prices.** The catalog is read again whenever a run opens and is never
   trusted past 00:00 UTC (the operator's multiplier), nor past 15 minutes,
   nor for another base address. A run counts each model at the dearest
   price it has seen since it opened; two rows for one model keep the
   dearer, field by field. A price raised between two reads is not seen
   until the next read: the cost header would close that, and Carpe Diem
   does not send it yet.
4. **Errors are the app's sentences.** No operator word reaches the engine:
   each status maps to a fixed sentence (`tr!`, six languages) in
   Anthropic's shape; the operator's body goes only to the local log, as
   its `code` when it is a plain code. 451 and 410 become 403
   `permission_error`, which the engine does not retry.
5. **Bounds.** `max_tokens` above the model's `max_completion_tokens` is
   refused, and a request whose ceiling does not fit the budget left is
   refused (never lowered: first addendum). A usage the model cannot
   produce (output past its limit, input past its context) or an operator
   cost past what the model can cost at all counts the ceiling and leaves
   the other runs alone. The low-balance sentence names the balance the
   operator reported, never a figure computed here.
6. **Connections.** A connection must send its head within 2 s and say who
   it is before it takes one of the 16 places; before that it holds a seat
   in a waiting room of 64, and a full room closes the newcomer. Every
   write to the engine has a 30 s deadline: a client that stops reading is
   cut, and its answer counted. `Host` must be `127.0.0.1:<port>` or
   `localhost:<port>`.
7. **The rest.** `close_run` cuts the run's answers under way at their next
   chunk, counts them, then returns; a run id cannot be opened twice. The
   token is a `Redacted` (its `Debug` is masked). An answer that ends on
   the chunk that passes the budget is handed on whole and counted from its
   usage; one cut after its usage was announced counts that usage and what
   was seen past it. The key is read once per run, off the service's
   thread.

The P4 gate's procedure is unchanged, with one more line: until Carpe Diem
sends a cost per answer, the comparison with `/buyer/usage` is the only one,
and a run whose `cost_unreported` equals its `requests` is measured on its
whole.

Mutants, one campaign on a copy (switched by an environment variable, one
build): 26 on these gates, the auditor's six survivors among them (a token
prefix accepted, the exact budget and reserve limits, the operator's body
handed on, the catalog never read again, a reservation that ignores the
others in flight), one per point above besides; 26 killed. One was first
placed after the head was read, where it changed nothing; placed before
it, it is killed.

## Addendum 2026-11-14: a full waiting room, and the files a request carries

A security review of the second pass found two gates still open:

1. **A full waiting room closed the newcomer**, so 64 silent connections
   reopened in a loop shut the engine out. Now a full room closes the
   connection that has waited longest without sending its head, never the
   newcomer, and a connection leaves the room as soon as its head is read:
   one that has presented its token is never evicted (a head that arrives
   together with an eviction wins). Tested by a flood of 80 silent
   connections reopened every 100 ms: the engine passes in under 3 s, ten
   times out of ten.
2. **An image or a PDF was counted at its bytes**, which says nothing of
   its tokens: a 4 000 by 4 000 PNG of 3 KiB, a PDF of two hundred empty
   pages. Each image is now counted at `max(1 600, width × height / 750)`
   tokens, its dimensions read from its own header (PNG, JPEG, GIF, WebP):
   Anthropic's formula on the image as sent, before any resizing, with its
   "about 1 600 tokens" after resizing as the floor (Claude docs, Vision,
   "Calculate image costs"). Each PDF is counted at 4 600 tokens a page:
   "1,500-3,000 tokens per page" of text plus the page as an image (Claude
   docs, PDF support), its pages read as the larger of its page objects and
   its declared `/Count`. A block counts the larger of that and its bytes;
   an image whose dimensions, or a PDF whose pages, cannot be read (a page
   tree in a compressed object stream, for one), or a document of another
   kind, is refused. The figures are Anthropic's: for another model family
   they are the same worst case taken on the image as sent, not a measure
   of that family. A request with images reserves far more than it will
   cost (a large screenshot sent to a model that resizes it), which is the
   price of a ceiling meant to be a maximum.

Mutants: the newcomer closed when the room is full, an image counted at
its bytes, a PDF's pages not counted, an unreadable PDF accepted; four
killed.

## Addendum 2026-11-15: a true refusal, a schema closed at every level

The audit's counter-check of the second pass scored it 9.3/10 with two
medium faults; this third pass closes them.

1. **A refusal says what it is.** A request whose ceiling does not fit what
   the budget has left was refused with "This run has reached its budget",
   nothing spent. It now has its own sentence, with its amounts ("This
   request may cost up to $X, more than what is left of this run's budget
   ($Y). Raise the run budget.", through `tr!`), and its own count,
   `PassStats.ceiling_refused` (also in `refused`). A budget really reached
   keeps its sentence. The reservation itself does not change.

   What the auditor measured, and what it asks of C4.3: a request of
   Claude Code's size (500 KB of context, `max_tokens` 32 000, at a
   Sonnet-class price of $3 and $15 a million) has a ceiling of about
   $2.40, against about $0.07 of real cost with the prompt cache. Every
   byte counts as a token at the dearest input price, which is what makes
   the ceiling a maximum and what makes it about 35 times the real cost
   here. Under the default $2.00 budget such a request is refused before
   anything is spent. C4.3 must therefore set `CLAUDE_CODE_MAX_OUTPUT_TOKENS`
   (at most the model's `max_completion_tokens`, which also keeps Claude
   Code's default 32 000 from being refused on a model with a smaller
   limit) and size the default budget of an engine run for this ceiling.
2. **The closed list holds at every level.** Below the top, every object
   has its closed list of keys: a message `role` and `content`; `metadata`
   only `user_id`; `thinking` only `type` and `budget_tokens`;
   `tool_choice` only `type`, `name`, `disable_parallel_tool_use`; a tool
   `type`, `name`, `description`, `input_schema` (a schema the model reads,
   kept whole), `cache_control`; `cache_control` only `type` and `ttl`; a
   `source` only `type`, `media_type`, `data`, `content`. Content blocks are
   a closed list of types, each with its keys: `text`, `image`, `document`,
   `tool_use` (its `input`, the model's own arguments, kept whole),
   `tool_result` (its `content` closed in turn), `thinking`,
   `redacted_thinking`. A key off its list is REMOVED and logged by its
   path; a block of any other type (`image_url`, `video_url`,
   `input_audio`, a server tool's result) REFUSES the request, as does a
   part that is not the shape it must be. The rule stays: never a paid
   extra that is not counted. Which types Claude Code really sends is read
   at C4.3's bench; a type it needs is added here by name.
3. **Freshness is held at the call.** A test opens a run, moves the
   service's clock past 00:00 UTC, and shows the next request read the
   table again and count at the new day's price: the mutant that never
   reads the catalog again at the call is killed.
4. **The waiting room.** The auditor's essay, 64 silent connections without
   a token, now lets the engine through (third addendum), and is a test.
5. **A PDF is refused, whatever it says it is.** A security review showed
   the page count of the third addendum to be no bound: a page tree in a
   compressed object stream (`/ObjStm`) or written with escaped names
   (`#`) hides its pages from a reader that looks for them in the clear,
   and the text of one compressed page has no limit, so 4 600 tokens a
   page was no maximum. The passthrough now refuses any `document` that is
   a PDF: declared `application/pdf`, or data that begins with `%PDF`,
   encoded or not, under any declared type; the engine reads
   "PDFs do not pass through the external engine. Convert the PDF to
   text." Claude Code reads a project's files as text, so it does not need
   them. A document in text passes and counts at its bytes; an image still
   counts at its worst case. `pdf_pages` and `PDF_PAGE_TOKENS` are gone: no
   heuristic is left. This supersedes the PDF half of the third addendum.

The auditor's six essays of the counter-check are tests
(`anthropic_passthrough/audit2_tests.rs`), each fault asserted gone. One
earlier line of this record said the ceiling "is a real maximum": it rests
on the closed body and on the allowances measured, not on a proof, and is
reworded so.

Mutants, one small campaign: the ceiling refusal saying the budget is
reached, `ceiling_refused` not counted, a nested key kept, a block of an
unknown type let through, the catalog never read again at the call, the
PDF refusal removed; six killed.

## Addendum 2026-11-16: Claude Code through ACP, its budget, and the gate measured

Lot C4.3 is the passthrough's first user. What it decided, and what the
P4 gate measured.

1. **The engine.** `subrosa-code run --engine claude-code` drives Claude
   Code through its ACP adapter (`@agentclientprotocol/claude-agent-acp`,
   Apache-2.0, checked at launch: its name, version 0.107.0 or later, its
   entry; measured with 0.107.0, which bundles Claude Code 2.1.323). The
   person installs it (npm) and names its folder in
   `SUBROSA_CLAUDE_AGENT_ACP`; the app ships no copy. The client
   (`src-tauri/src/code/acp/`) speaks ACP 1 over stdio, offers no file
   system and no terminal of its own (the engine works on the folder
   itself, in its jail), and refuses any other method the engine asks.
2. **The run's token, never the key, by construction.** The CLI resolves
   the key (its environment or the keychain) and hands it to a
   passthrough of its own (`start_with_key`, the `Fixed` source), never to
   the engine. The engine's environment is the closed list of ADR-0127's
   addendum plus the grant's variables (`ANTHROPIC_BASE_URL`,
   `ANTHROPIC_AUTH_TOKEN` the run's token, every model alias), and its
   command is checked before the spawn: a variable named
   `ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN`, `SUBROSA_DEV_API_KEY` or
   `CARPE_DIEM_API_KEY`, or any value that holds a `cdm_` key, and it does
   not start.
3. **Its settings, injected, its own never read.** The session is opened
   with `settingSources: []` (no setting of the person's or the folder's:
   a project's `.claude/settings.json` could allow `Bash(*)` or run its
   hooks before any rule saw them) and the app's settings (Claude Code's
   `--settings`): every tool on an `ask` list, so each call reaches the
   client; `WebFetch` and `WebSearch` denied; the automatic mode off;
   `bypassPermissions` refused three times (the adapter is told
   `allowDangerouslySkipPermissions: false`, the settings
   `disableBypassPermissionsMode: "disable"`, and a session or a mode
   update that offers it stops the run). A trusted folder's `CLAUDE.md`
   (else `AGENTS.md`), 64 KiB at most, is appended to the system prompt.
4. **`CLAUDE_CODE_MAX_OUTPUT_TOKENS`** is the model's
   `max_completion_tokens` from the operator's catalog (`Grant.max_output`).
5. **The default budget of an engine run is $5.00**, against $2.00 for a
   Hermes run: the audit's ceiling of a Claude Code request at a
   Sonnet-class full price is about $2.40, and Claude Code sends requests
   in parallel (the fast model, subagents), so two ceilings in flight must
   fit, plus what was spent. The CLI always takes `--budget`; the $5.00 is
   the figure the run bar's default (C2.5, C4.5) is to take for an engine
   run. At the day's prices, `claude-sonnet-5-5` with 128 000 output
   tokens has a ceiling of about $1.28 for a 500 KB request.
6. **Diagnostics after an edit.** The settings carry a `PostToolUse` hook
   on `Edit|MultiEdit|Write|NotebookEdit` that runs an app-written script
   (`acp::diagnostics`) in the engine's jail: it reads the formatter plan
   the APP wrote for that call (`checks::formatter_for`, a project
   formatter only in a trusted folder) and runs the formatter in check
   mode, the file on its input, never written; what it reports (a syntax
   error, a file not formatted as the project formats) reaches the model
   as the hook's `additionalContext`. The plans and the script sit in the
   engine's home, outside its writable state folders: a jailed process
   cannot forge one (tested under `sandbox-exec`).
7. **Closed by construction:** only a new run, in build mode, in a folder
   the person trusts (`--trust-folder`), under the macOS jail. Resume,
   plan mode, a folder not trusted and another OS are refused with a
   sentence. A later lot opens them.

**The gate, measured on 2026-11-16** (the bench's three terminal tasks of
`gate20` with `claude-haiku-5-5`, one pass, $0.40 a task; the balance
($2.13) did not allow `claude-sonnet-5-5` with a margin):
- 17 calls on the passthrough (`code run <id>`, status 200), 17 events in
  `/buyer/usage` over the same window, all of `claude-haiku-5-5`;
- what the passthrough counted, $0.008818 for 451 834 input tokens (cache
  reads and writes included) and 7 225 output tokens, against
  $0.0088182 and exactly the same tokens in the operator's ledger:
  **-0.0025 %** (the run's figure is rounded to the millionth), no answer
  counted at its ceiling;
- the app was running during the measure with the same key; the window
  and the model told its calls apart (none of `claude-haiku-5-5` in it);
- score: 2 of 3 resolved. `term-git-recover` failed on the CLI's own
  policy: its first command was compound, the rules asked, and
  `--approvals checks` denied it, as it denies Hermes' (an equal
  comparison with Claude Code's own provider was not run: no Anthropic
  key, and three tasks do not measure the noise).

Over the 26 calls of the smoke runs and the bench, no request was
refused (`PassStats.refused` 0): no block type Claude Code sends is
off the closed list. Which fields were removed is not known yet: the
passthrough logs them through `tracing`, which the code CLI does not
print. Routing that log to the CLI's stderr is a follow-up.

## Addendum 2026-11-16: what a security review of C4.3 found, closed by construction

Three medium defects, each an opening that failed open; each is now a
test and a mutant.

1. **A configuration folder per run.** `CLAUDE_CONFIG_DIR` was one folder
   shared by every run and writable from the jail: a run could leave
   settings, hooks or commands for the next. Each run now gets a new
   folder, `sessions/claude/<run id>` (`acp::config`), made by the app
   outside the jail (every folder on the way checked to be a real folder,
   a link or a file in its place removed, never followed), holding the
   app's template alone (`settings.json`, the injected settings, never
   `bypassPermissions`), and removed at the run's end. Before it goes, the
   app copies out a closed list, the session transcripts
   (`projects/<name>/<session>.jsonl`, plain files read without following
   a link) into `claude-code-kept/<run id>`, outside the jail; never
   settings, hooks, commands, agents or plugins, and nothing is copied
   back into a run's folder. Claude Code's shell temp folder
   (`CLAUDE_CODE_TMPDIR`) is inside that folder too.
2. **One resolver for paths.** A file tool's path was made absolute by a
   second, naive resolver: `~`, `~user` and `..` reached the rules
   unfolded. The raw text now goes through the rules' own resolver
   (`rules::paths::absolute`, which C3.1 uses for a command's folder),
   which folds `..` without the disk as the engine's file tools do (Node's
   `path.resolve`) and expands `~` and `~/` as the engine does. What it
   cannot resolve as the engine would (`~user`, which the resolver takes
   for another person's home and the engine for a relative name) asks,
   whatever the rules say.
3. **A closed schema per tool, and patterns judged as paths.** Each
   tool's input has a closed list of keys (Claude Code 2.1.323's
   `sdk-tools.d.ts`; `Task`/`Agent` without `mode`, `isolation` or
   `team_name`, `Bash` without `dangerouslyDisableSandbox`, `Read`
   without `allow_large`): a key off it refuses the call. `Glob`'s
   `pattern` and `Grep`'s `glob` that are absolute or hold `..` or `~` are
   judged as paths: their fixed part before the first wildcard joins the
   call's paths; one with no fixed part, or with a `..` or `~` past a
   wildcard, asks. `Grep`'s `pattern` is a regular expression over
   contents, not a path.

## Addendum 2026-11-16: the second pass of C4.3, after an independent audit (6.5/10)

The audit ran the real adapter (0.107.0) and Claude Code (2.1.323)
against a fake operator and a fake model. Two claims of the first
addendum were wrong, and are corrected here: **not every call reached
the client** (point 3 said "every tool on an `ask` list, so each call
reaches the client"), and **`permissionMode: "default"` had no effect**
(the adapter sets the mode from its own reading of the folder's
settings, after the client's options).

1. **A closed list of tools, enforced three times (E1).** Claude Code
   2.1.323 offers 21 tools; 13 of them never asked (`CronCreate` wrote a
   durable task with a planted prompt in the person's folder; `EnterWorktree`
   created a branch outside the jail). Now:
   - the session is opened with `options.tools` = `Bash`, `Read`, `Edit`,
     `Write`, `NotebookEdit`, `Agent` (`settings::ENGINE_TOOLS`), each on
     the `ask` list: every other tool is absent for the model;
   - belts: `CLAUDE_CODE_DISABLE_CRON`, `_WORKFLOWS`, `_WEB_FETCH`,
     `_MCP_TASKS`, `_BUNDLED_SKILLS`, `_CLAUDE_API_SKILL`,
     `_CLAUDE_CODE_SKILL`, `_ADVISOR_TOOL`, `_ARTIFACT`, `_AUTO_MEMORY` (each
     name read in the binary);
   - the passthrough is opened with the same list (`OpenRun::tools`): a
     request that offers the model any other tool is refused before
     anything is sent, counted (`PassStats::tools_refused`) and logged, and
     the CLI stops the run on it;
   - the client refuses a call of any other name, logged.
   Measured with the real engine against a fake model asking for
   `CronCreate`, `EnterWorktree` then `ls`: the four requests offered the
   six tools exactly, nothing was written under `.claude/`. `Glob`,
   `Grep`, `LS`, `MultiEdit`, `TodoWrite`, `Task` and `BashOutput` are not
   tools of 2.1.323: their classification is gone (dead code), and so is
   the pattern reading of the security review's third point, which only
   they used; a call of one of them is refused by name.
2. **The mode is Sub Rosa's, and checked (M1).** A folder's
   `.claude/settings.local.json` opened the session in `acceptEdits`, its
   `settings.json` in `plan`. The client now reads the mode `session/new`
   reports: `default`, it goes on; another, it sends `session/set_mode
   default` and goes on only if the engine accepts; none said, the run
   does not start. Any `current_mode_update` to anything but `default`
   (`bypassPermissions` first) cancels the turn and stops the run, before
   any later permission is answered.
3. **The engine dies with the CLI (M3).** An engine that ignores the end of
   its input, and the children it left (a child, a detached one, a double
   fork reparented to launchd, a `nohup`), lived on after a SIGKILL of the
   CLI until the next run. The CLI now starts a watch: itself again, outside
   the jail, in a process group of its own, ignoring hang-ups and
   interrupts, its input a pipe the CLI holds. When that input closes,
   whatever ended the CLI, the watch sweeps the engine's run by its mark
   with the reaper the next run uses (`reap_an_earlier_run`, its belt
   included) and ends. Tested end to end: 0 survivor of the six processes.
4. **Tests of the run itself (M2).** `cli/engine_run_tests.rs` (the
   environment, the mode updates, the watch's arguments) and
   `tests/code_acp_cli.rs`, the CLI end to end with its real jail, proxy
   and passthrough against a fake operator and a fake ACP agent: a mode
   switch mid-turn, a session opened in another mode, the environment, a
   project's hook that refuses, a permission during the handshake, a
   refused tool, the death of the CLI. The audit's six surviving mutants
   are killed (one campaign, `mutants2.json` of the lot).
5. **What the passthrough removes from Claude Code's requests**, read in
   its log, now printed on the CLI's stderr: the field `output_config`
   (the effort setting) and the beta flag `effort-2025-11-24`, on every
   request of the bench; no other field or tool, no request refused over
   21 real Sonnet and Haiku calls.

**The bench's policy is the same for both engines.** Hermes and Claude
Code run with the same rules and `--approvals checks`. The rules do not
penalize a composition: each command of a line is judged and the line is
the strictest of them. The bench's asks came from one part each:
`git reset --hard` and `git merge` (they rewrite the repository: asked by
design), `rm -rf "$t"`, `sqlite3 shop.db`, `python3 -c`, words with
wildcards (`head *.c`, a `for` over `*.py`), and `git reflog -n 30`, the
one gap: `git reflog` with options first is the listing (git reads a
subcommand only in first place), now a default rule (`git reflog -*`;
`expire`, `delete`, `exists` stay asked).

**The P4 gate's measure, on the final binary** (2026-11-16, 11:09:52 to
11:12:45 UTC, five terminal tasks of `gate20`, `claude-sonnet-5-5` with
`claude-haiku-5-5` as the fast model): 21 calls on the passthrough, 21
events in `/buyer/usage`, paired one by one on model, input and output
tokens (171 669 and 5 284 in all); $0.091067 counted against $0.0910708
billed: **-0.0042 %**, the largest difference on one call $0.000004 (the
day's multiplier as read). Score 2 of 5 (`fix-makefile`,
`circular-import`), every failure a command the policy asked about and
`--approvals checks` refused.

## Addendum 2026-11-16: a refused tool stops the run at once

The counter-check of the second pass (9.5/10) found the stop on a refused
tool lazy (P2-B1): the CLI read `tools_refused` at its 500 ms tick, so the
next request could pass and the run end `completed`. Now the passthrough,
at the first request offering a tool off the run's list, closes the run's
token (every later request is refused 401, nothing sent) and halts the
run's driver at once (`halted(run_id)`, a notification the CLI waits on
beside the engine's messages); `tools_refused > 0` fails the run however
its turn ended. Tested in the passthrough (the next request refused and
never sent, the halt within a second) and end to end. The two surviving
mutants of the counter-check (P2-B3) are killed: a session that names no
mode does not start a turn (end to end), and tool names compare exactly,
case included (`bash` is not `Bash`, in the passthrough).

## Addendum 2026-11-17: opencode through ACP, and the engine chosen per run (lots C4.4 and C4.5)

opencode (`opencode acp`, npm `opencode-ai`, MIT, measured with 1.19.5) is
the second external engine. It speaks the OpenAI chat completions API, not
Anthropic's Messages, so it does **not** go through this passthrough: its
provider is the run's **completion proxy** of lot C4.1b (ADR-0127 addenda:
the run's own port and token, a closed list of fields, the run's backend on
the `/v1` rail, the run budget as a stop line metered from the operator's
reported cost, ADR-0124). The key stays with the backend; the engine holds
the run's token. What C4.3 built is reused as it is: the ACP client, the
translator, the permission path (rules, trust, hooks, one action, refusing
first), the jail, the egress proxy, the closed environment, the watch.

1. **Its configuration is the app's alone.** The whole of it travels in
   `OPENCODE_CONFIG_CONTENT` (`acp::opencode::config`): one provider
   (`subrosa`, the completion proxy), one model for everything, the
   `build` agent alone (`plan`, `general`, `explore` disabled), no MCP
   server, no plugin, no instruction file, no sharing, no updater, no
   language server, no formatter, no snapshot. The project's configuration
   is switched off (`OPENCODE_DISABLE_PROJECT_CONFIG`: `opencode.json`,
   `.opencode/` with its agents, commands, plugins and tools, and its
   `AGENTS.md`); a trusted folder's `AGENTS.md` (else `CLAUDE.md`) reaches
   the model through the app, as for Claude Code. `HOME` and the four XDG
   folders are new for each run, so the person's `~/.config/opencode`,
   `~/.opencode` and stored logins are never read. The configuration
   folder (`XDG_CONFIG_HOME`, `<engine home>/config-runs/<run>`) is made by
   the app outside the jail's writable state: the engine cannot add an
   agent, a command, a plugin or a tool to it, nor install there. Any
   `OPENCODE_*` or `OTEL_*` variable off a closed, exact list refuses the
   start (`opencode::variable_refusal`).
2. **A closed list of tools, held three times.** The permission `*` is
   `deny`, which takes every other tool off what the model is offered;
   `bash`, `read`, `edit` (which covers `write`) and `external_directory`
   are `ask`, so each call reaches the client. Measured with 1.19.5: the
   model is offered exactly `bash`, `edit`, `read`, `write`. The completion
   proxy holds an `EngineGate` (`hermes_bridge::headless`): a request that
   offers any other tool, or names another model, is refused (403) before
   anything is sent, the proxy is closed for good, and the run's driver is
   woken and stops the run (as the passthrough does for Claude Code). The
   client refuses a call of any other name, and judges each call on its
   closed schema (`opencode::SCHEMAS`).
3. **One mode, checked.** `session/new` must say `build` and offer nothing
   else, and name the run's model and offer nothing else (its
   `configOptions`); any later update to another mode or model stops the
   run. A prompt that starts with `/` (an opencode command, which may name
   its own agent or model) is refused.
4. **A permission request is judged on the call, not on itself.**
   opencode's requests carry neither the tool nor its input (a read's is
   `{}`); the call's name is its announcement's first title, its input the
   last whole one its updates gave (`Translator::call_input`), and a call
   it asks about twice (`external_directory`, then the tool) is judged
   once. No input known: refused. opencode never expands `~`: such a path
   is judged as the folder's `~` and asked about.
5. **Its own traffic off** (names read in the binary): the model catalog it
   fetches every hour from `models.opencode.ai` (`OPENCODE_DISABLE_MODELS_FETCH`),
   the updater, the default plugins and every package plugin
   (`OPENCODE_DISABLE_DEFAULT_PLUGINS`, `OPENCODE_PURE`), language server
   downloads, the embedded web pages; and the npm install of
   `@opencode-ai/plugin` in every configuration folder (`registry.npmjs.org`),
   which it skips for a folder it cannot write or whose manifest and lock
   already list the package: the app does both.
6. **The version** is checked twice: its package manifest, when there is
   one beside the binary, before the start; `agentInfo` at `initialize`
   (`OpenCode`, 1.19.5 or later) always.
7. **The engine is chosen per run** (C4.5): `--engine hermes|claude-code|opencode`,
   Hermes when none is named; `subrosa-code engines` lists what is
   installed (Hermes in the app's data, Claude Code's adapter named or on
   the `PATH`, opencode named or on the `PATH`), each checked as a run
   would check it. The app's "Agent CLI access" setting (the sandboxed
   Hermes driving an installed CLI, its state folders opened to the jail)
   is retired: the soul no longer offers it, Settings explains what
   replaced it, and an earlier flag is removed at the next runtime start.
   The app's run bar still runs Hermes alone: an engine run from the app's
   own window is a later lot.

Closed by construction, as for Claude Code: a new run, build mode, a
trusted folder, macOS. A model whose id holds `gpt-` makes opencode offer
`apply_patch` instead of `edit` and `write`: refused by the gate, the run
stops (fail closed); opening it is a later decision.

**A request waits for its call's input.** On the real bench, opencode
sometimes asked a permission before the update that carries the call's
input, and twice before announcing the call at all: the client refused
those calls (fail closed, but wrong). A request whose call is not yet
announced whole (its name and its input's required key) now waits for it,
10 s at most, then is refused.

**The gate, measured on 2026-11-17** (`kimi-k2-7-code`, the model Hermes
was measured with on these tasks; the five terminal tasks of `gate20`
C4.3 used; $0.50 a task, `--jobs 1`, `--approvals checks`):
- counting within 1 %: 74 completions of the run against 74 events of
  `/buyer/usage`, paired one by one on model, input and output tokens,
  $0.274167 counted against $0.2741664 billed (**+0.0002 %**, the largest
  difference on one call $0.0000005); after the fix above, 36 against 36,
  **+0.0036 %**. The run's side is the operator's reported cost of each
  completion, through the run's backend (each printed by the CLI);
- 0 `code egress` row over the 11 real runs;
- score 3 of 5 on both passes. The first pass's two failures were the
  race above; the second's are the shared policy (`git reset --hard`,
  `sqlite3 shop.db`, asked, refused by `--approvals checks`), as for Hermes
  and Claude Code. A score "within the noise of its own provider" is not
  measurable: opencode has no provider of its own, and five tasks do not
  measure the noise. Cost of the lot: $0.3157.

Mutants, one campaign on a copy (19): a tool off the list let through by
the gate, by the client or by the configuration, another model, a key off
a schema, a folder other than the run's, the project's mode accepted, a
mode update ignored, the project's configuration or the catalog switch
removed, a variable off the list passed, the key as the provider's token
(end to end), the engine not the one asked, Hermes not the default, the
request judged on its own input (end to end), judged before the input is
known, the retired setting still opening; 19 killed.

## Addendum 2026-11-17: opencode, second pass (after the audit, 6.4/10)

Two claims of the first addendum were too strong: "its configuration is the
app's alone" (the machine's own opencode configuration is read after the
app's, and the engine's `HOME`, which it reads as a configuration folder,
was writable by the run's commands), and "each call is judged" (a command
of the run held the local server's password and could drive it). Each is
now closed by construction.

1. **The machine's configuration** (É1). opencode 1.19.5 reads, after
   `OPENCODE_CONFIG_CONTENT`, a closed list of sources found in its binary
   (`Config` `Dt()`, `Rt()`, `Pt()`): the managed folder
   `/Library/Application Support/opencode/` (`opencode.json`,
   `opencode.jsonc`) and the MDM profile `ai.opencode.managed.plist` under
   `/Library/Managed Preferences/` and `/Library/Managed Preferences/<user>/`
   (read through `plutil`); `OPENCODE_TEST_MANAGED_CONFIG_DIR` points the
   first elsewhere and is refused like any variable off the list. The other
   sources it reads (an organisation's remote configuration, a provider's
   `.well-known`) need a login its new data folder never holds. A run does
   not start while any of them exists (`opencode::managed_refusal`: the
   folder, the profile at the top or under any user's folder, a folder that
   cannot be listed), `subrosa-code engines` says so, and the engine's jail
   refuses to read them (`managed_profile_section`, before the network
   section).
2. **What the run's commands hold, and reach** (M1). opencode runs its
   commands with `$SHELL`, and they inherit its whole environment
   (`ShellTool.shellEnv`). `$SHELL` is now a `zsh` of the app's
   (`opencode::SHELL_WRAPPER`, read-only to the jail) that removes
   `OPENCODE_SERVER_PASSWORD` and `OPENCODE_CONFIG_CONTENT` (the run's
   token) before running `/bin/zsh`. `HOME` is an empty folder of the
   app's beside the configuration, read-only to the jail, so
   `$HOME/.opencode` (agents, commands, plugins, `opencode.json`) cannot be
   planted. **What stays within the reach of the run's commands**, said
   exactly: the loopback ports of the run (its egress proxy, the completion
   proxy, opencode's local server), each refusing a request without its
   credential, which the commands no longer hold; opencode's state folders
   (`XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`: its session
   database, its caches; with package plugins, external skills and the
   project's configuration off, nothing there is loaded as configuration);
   and whatever the jail grants any command (the folder, the temp folders,
   the run's proxy). The run's token is no longer in the commands'
   environment; were it found, it opens one run's completion proxy, its
   closed lists and its budget, nothing else.
3. **Every closure tested** (M3): a prompt opening with `/`, a request
   whose call never says its input (refused at 10 s), one whose input comes
   late (judged on it), a call allowed that must not allow the next (each
   call judged once), all end to end with the real CLI and a fake
   `opencode acp` (`fixtures/opencode_fake_agent.mjs`); the start refusing
   a variable off the list, in `start_engine` itself.
4. **The run's backend dies with the CLI** (M4). The watch left outside the
   jail now also stops the run's backend, the process that holds the key,
   by its record (its exact pid and the executable it was started as,
   once launchd has adopted it); a run that ends in order stops it first.
   The code CLI's Hermes runs get the same watch (`start_watch`, `hermes`):
   before, their runtime and backend outlived a killed CLI until the next
   run. Claude Code's runs have no backend (the passthrough is in the CLI).
   This is also why three played backends of the previous gate outlived it:
   the test that kills the CLI left them; it now requires the backend dead.
5. **A `gpt-` model** (B1) is refused before the start with a sentence,
   and `subrosa-code engines` says it.

**The gate's score, measured** (M2, 2026-11-17): Hermes on the same model
(`kimi-k2-7-code`), the same five tasks and the same policy, 4 of 5 for
$0.1546; opencode 3 of 5 for $0.0415. The one task apart
(`term-sqlite-query`): both were refused `sqlite3 shop.db`; Hermes then
read the answer with its read-only tools (file search, `git_read`), which
opencode's closed list does not hold. One task in five is within the noise
of five tasks; the gate holds on this measure and no more.

Mutants, one campaign on a copy (11): the machine's configuration
accepted, read by the jail; the commands without the app's shell, with the
password, with a writable `HOME`; a `/` prompt sent; a request granted at
its deadline; a call allowing the next; the start's variable check
removed; the backend left by the watch; a `gpt-` model not known.

## Addendum 2026-12-01: what an engine's runs keep does not pile up (L86)

`code-cli/opencode-kept/<run>/opencode.db` was kept for ever. `finish`
now tidies that folder after it has kept the run's own: only the newest
twenty runs stay (by their folder's time), none older than thirty days,
and the run that just ended whatever its age. Only real folders are looked
at, never a link. The same folder of the other engine
(`claude-code-kept`) is not tidied yet.
