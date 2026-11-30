# ADR-0148: A run asks the Studio, and the person pays

Date: 2026-11-29. Status: accepted. Lot C8.9 of the Code plan (idea 12,
"the Studio at the service of the code"). Builds on
[ADR-0008](0008-studio-media-proxy-in-tauri.md) (Studio requests leave from
the app, with the key it holds),
[ADR-0084](0084-protected-mode-is-a-local-pin-guard-enforced-where-requests-leave.md)
(protected mode where media requests leave),
[ADR-0120](0120-the-assistant-proposes-workflows-and-never-runs-them.md)
(running something that costs stays a person's gesture that sees the
price), [ADR-0124](0124-the-code-timeline-observes-and-attributes-every-write-it-never-intercepts.md)
(the timeline, and the structural rewrite's apply window in the addendum of
ADR-0125), [ADR-0126](0126-code-rules-judge-each-command-and-ask-what-they-cannot-read.md)
(secret files), [ADR-0127](0127-a-run-reaches-the-network-only-through-its-own-proxy.md)
(the run's network), [ADR-0131](0131-a-run-s-provenance-is-a-signed-hash-chain-exported-as-a-git-note.md)
(provenance), [ADR-0140](0140-the-jail-writes-nothing-read-outside-it.md)
(the jail) and [ADR-0141](0141-the-auto-mode-judge-answers-only-what-the-rules-leave-to-the-person.md)
(trust labels, who may grant). No migration: number 093 stays unused.

## Context

The app a person builds in Code mode needs an icon, a splash image, a
picture for its store page. The agent cannot make one: a code run's runtime
has no Studio server (`june_media` is left out of its configuration), and
its completion proxy serves completions alone. So the person leaves the run,
generates in the Studio, exports, renames, resizes by hand and drops the
files into the right folder of an asset catalog, where a missing size or an
alpha channel is found at upload time.

Doing it from the run raises four questions the plan's pilot named:

- **Who spends.** A picture costs real money. A run in Auto has nobody
  watching; a model choosing to spend is a model deciding a price
  (ADR-0120 refused exactly that for workflows).
- **What the Studio's answer is worth.** It comes back into the agent's
  context. If any of it could approve a call or widen a permission, the
  Studio would be a way around C8.1.
- **What leaves.** A picture to start from is a file of the folder; the
  description is the agent's text. Either can carry a secret.
- **Where it lands.** The app, not the jailed agent, writes the files, in a
  folder the agent can also write: the same race the timeline's writer and
  the structural apply already close.

## Decision

1. **Two tools of the `subrosa_code` MCP server, the rewrite's shape.**
   `studio_asset_quote` costs nothing and writes nothing: the kind (a closed
   list: `ios_app_icon`, a complete iPhone and iPad icon set with its
   `Contents.json`; `image`, one PNG of a width and height between 16 and
   2048), the place (a folder named `*.appiconset`, or a path ending in
   `.png`), the model named by the agent, the price from the operator's
   public table, the files it would write; an id kept 30 minutes.
   `studio_asset_generate` takes that id. The plugin frames it like an
   apply: its `/step/begin` names the quote, and the app opens a window for
   that quote and that call only (`code::studio::open_window`). Without the
   step (a request on the folder token by the agent's own command, a
   session no run follows), it is refused before anything is shown.
2. **The person's Generate is the only way to spend, in the types.** The
   app shows the quote on a card in the run bar (`subrosa://code-studio`,
   read on mount, never polled): what is asked, the model, the price, the
   files and their place, the picture it starts from, the agent's
   description framed as words the person did not write, and "Without
   sandbox" on Windows. The window's Generate (`code_studio_answer`) makes
   the person's `PersonGesture`, a **fifth maker** of ADR-0141's closed
   list (`authority_tests::MAKERS`), and `operator::make`, the one function
   that reaches the paid routes, takes it. Decline, no answer within 8
   minutes, a closed step: nothing sent, nothing spent, the quote gone.
   A card is answered once. Plan refuses the tool (a tool off its list);
   Build and Auto alike wait for the person: Auto's judge is never asked,
   because the rules see an MCP tool as mode-only and the card is the
   app's, not the runtime's approval.
3. **The cost is the run's, said before, held before it is spent.** The
   quote states it; the card repeats it; the quote must fit what the run's
   budget has left before the card is shown. After the person's Generate,
   and before anything is sent, the quote is **held** of the budget in one
   step under the guard's lock (`RunGuard::try_reserve_side`, lot C8.3's
   hold for the code wiki, the same hunk): requests answered together
   never pass on the same remainder, and one that does not fit is refused
   unsent. The hold then **settles** at what the request cost
   (`settle_side`): the operator's `x-carpe-cost-usdc-micro`, counted even
   above the quote; without it, the quote, on a success or a server error
   (the operator may have charged); nothing on a request it refused (4xx),
   whose hold is given back whole. Nothing returns between the hold and
   its settling. (A check of the budget apart from its adding was the
   first version; the coordinator's security review of 2026-11-29 found
   that two generations answered together both passed it.)
4. **No fallback, fail closed.** The model is the agent's choice, sent
   exactly; a model the table does not price for that kind (an edit model
   for a picture from nothing, a picture model for an edit) is refused with
   the ten cheapest of the kind named, never one picked for the agent. A
   refusal or an error of the operator is said, "No other model was
   tried", and nothing is written. One request, the sync routes only
   (`/image/generate`, `/image/edit`): a model the operator serves only
   through its queue fails on the edge cap and is said so. A key that is
   not Carpe Diem's has no price table: refused.
4b. **A watermark is said before it is paid for.** Measured on the gate's
   first run: a `standard` tier picture comes back with the operator's
   watermark in a corner, `hide_watermark` notwithstanding, which an icon a
   person ships cannot carry. The quote reads the model's tier from the
   operator's catalog (`/v1/models`, never guessed: unreadable means
   nothing is claimed), tells the agent to quote a premium model for
   something the app ships, and the card says it in the person's words.
   Nothing is refused for it: a draft may be cheap.
5. **Nothing secret goes to the Studio.** A place or a picture whose path
   is not plain, sits in `.git` (in any case), is a credential or a secret
   file by either of the app's lists (`path_confinement::is_secret_file`,
   C3.5's `secret_named_by` with its index: a hard link to a secret
   included) is refused; the picture is read through the folder's
   descriptors (a link refused, at most 5 MB, PNG, JPEG or WebP only) at
   the quote and again at the person's Generate, so what is sent is what is
   there then. A description holding a key's shape or what the house's
   masker hides is refused, never masked and sent.
6. **The app makes and writes the files.** `preset` decodes the picture,
   cuts it from its centre, lays an icon on white (the store refuses an
   alpha channel) and writes each size with Lanczos; the files go through
   the timeline store's fenced root (descriptors, no link followed, no git
   folder the store knows written into) inside `while_call_open` of the
   generate call, on the blocking pool (the code service answers every
   runtime from one thread: a render or the secret index's walk there
   would stall every run's step, measured as a 30 s timeout of another
   call's `/step/begin`): the step records them, the provenance journal with it
   (ADR-0131), the review lists them, the timeline undoes them. Nothing is
   written by the model or the agent.
7. **What the Studio returns is untrusted text.** Both tools are labelled
   `other` by name in `trust-sources.json`; the result holds only what the
   app wrote (made or not, the files, the model, the cost, a sentence of the
   app's). A refusal quotes at most 300 characters of the operator's error,
   inside that untrusted result. A result that claims an approval taints an
   Auto run like any other (C8.1). The module that answers the agent names
   no rule's writer and makes no gesture (tested).
8. **The CLI is not asked.** A run of the command line has no window: its
   Studio tools refuse ("no window for the person to answer"). A budget
   given to the CLI in advance would be the other road the plan allows; it
   is left for a later lot.
9. **The egress is the Studio's.** The request leaves from the app, with
   the app's shared media client (`carpe_diem::media::media_http_client`,
   the host being the person's own operator, `carpe-diem.xyz`, which the
   egress list declares; there is no line named `studio-media`: corrected
   2026-11-29) and protected mode's guard, the key read from the keychain at the line that
   sends it. The run's own proxy (C4.1) is not involved: the jailed agent
   reaches nothing new.

## Consequences

- The plan's gate, measured once (see the addendum below): a complete iOS
  icon set generated by the real operator through this path, written in
  the step of its call, compiled by Xcode's `actool` without a warning.
  "Accepted at review" by the person remains theirs to say.
- The MCP server's deadline grows from 120 to 600 seconds (the card waits 8
  minutes); every other tool keeps its own shorter deadline.
- A Studio card answered after the call gave up does nothing: the quote is
  gone with the call.
- Not a durable row (ADR-0018 is about work that must outlive the
  process): a request lives exactly as long as its call, in memory. An app
  that quits takes the card with it, and nothing was spent; the run asks
  again. Desktop only, as Code mode is.
- Windows: the function makes sense there (the app writes through its
  path-checking writer); the card says "Without sandbox".

## Alternatives rejected

- **The runtime's approval card as the gesture.** The window answers the
  runtime directly, so the app would trust a call that arrives as
  "approved"; an agent's command holding the folder token could call the
  route during an approved call. The app's own card, answered by a command
  only the window invokes, puts the gesture where the spending is.
- **Spend within the run's budget without asking.** The run budget caps
  completions the person launched; it was not set as consent to buy
  pictures. A Studio allowance of its own may come with the CLI's road.
- **Give the code runtime `june_media`.** Its tools spend on the model's
  word (the chat's soul asks it to confirm), write into the gallery, not the
  folder, at no size an asset catalog wants.
- **Let the agent resize and write.** The agent would run image tools in
  the jail on files the app cannot vouch for; the sizes, the opacity and
  `Contents.json` are facts the app can write itself.
- **Fall back to the cheapest model when the asked one fails.** A price the
  person did not see.

## Addendum 2026-11-29: the operator's words stay out, and nothing is replaced unsaid

The cross-check of the lot (`_pilot/audit-c89`, 8.6 out of 10: two medium and
six low defects) is answered by structure, not by chasing languages.

1. **The operator's free text never reaches the agent (supersedes the last
   sentence of decision 7 above, which let 300 characters of it through).**
   The agent reads a code and a status in a sentence of the app's:
   `studio_refused` (4xx), `studio_failed` (other statuses), `studio_no_picture`,
   `studio_unreachable`, `studio_cut`, `studio_unreadable`. The operator's own
   body, and a transport error (which carries an address), go to the local
   log (`tracing`), never to the model. The price table is the operator's
   text too: a model id is repeated to the agent only if it has the shape of
   an id (letters, digits, `.` `_` `:` `-`, at most 64), and a kind that is
   not one of ours is said "different". The English-only `claims_authority`
   heuristic (nine of ten languages unmarked in the audit) is therefore no
   longer the belt it had to be: there is nothing foreign to mark. The person
   reads the outcome in the window, in the six languages (`t()`), never the
   operator's words.
2. **Nothing is replaced unsaid.** The quote lists the files of its plan that
   already exist (`replaces`, read through the folder's descriptors, a link
   counted, never followed), the card repeats them, and the result lists what
   was replaced. The person's Generate covers **that list**: it is read again
   when they answer, before anything is sent (so before anything is
   charged), and again at the write, inside the call's step. A list that
   changed refuses the write, keeps the quote (the same id shows the new
   list on a new card) and says so to the agent and to the person.
3. **Charged, said (B1, B5).** A connection that was refused counts nothing
   (nothing left). A line cut or a timeout after the request left, and a
   server error with no cost header, count the whole quote and say "the
   operator may have charged" to the agent (`maybe_billed`) and to the person
   (an outcome of kind `unconfirmed`).
4. **The mask is the house's, and its limit is said (B2).** `meeting::spec`
   and `auto::mask` recognise key shapes (`AKIA`, `ghp_`, `sk-ant`, `cdm_`,
   a PEM block, a bearer or JWT, a long mixed token) and `NAME=value`
   settings named like a password or a token (`password=`, `DB_PASS=`,
   `API_KEY=`). A password or a token written **in a sentence** is not
   recognised, in English as in any other language (`password: x`,
   `mot de passe : x`, `Passwort:`, `contrasena:`, `my token: 7d2f...`). This
   lot does not chase the languages: the person reads the description on
   the card before the gesture, and the card says it in one sentence. The
   test pins the limit, so a change of the masker is a change of these
   words.
5. **76x76 at 1x leaves the icon set (B3).** It was for the non-retina iPads
   of iOS 9 and earlier, `actool` notes it inapplicable from iOS 10 and the
   app targets iOS 15; the set is 12 images and `Contents.json` (13 files).
6. **The watermark claim says what was measured (B6).** Measured on a
   generator's pictures (the gate's run); for an edit model it is deduced
   from the operator's catalog (`standard` tier), and the quote and the card
   say "deduced from the catalog, not measured".

## Addendum 2026-11-30: nothing is paid for a file that cannot be written, no id of the operator's is repeated, a picture paid for is kept

The confirmation of the second pass (9.4 out of 10, six low defects D1 to D6,
one surviving mutant, two blind spots) is answered by structure.

1. **D2: the places are looked at before anything is sent.** `ground_of` reads
   the place of every file of the plan through the folder's descriptors,
   never following anything, at the quote, when the person answers, and at the
   write. An ordinary file with one name is listed as replaced (and only
   that). A folder, a symbolic link, a hard link (a file with other names), a
   file that is neither (a pipe), a link or a file where a folder of the way
   should be: refused with the cause (`code_studio_way`), before any price is
   read at the quote and before any card at the generate, with nothing sent
   and nothing spent. Found after the person's yes and before the send, or at
   the write, the same rules apply (outcome `blocked`).
2. **D1 supersedes "a plain id may be repeated" (second pass, item 1).** The
   agent is told only the models the app knows: `known_models.json`, frozen
   from the catalog the site publishes (checked 2026-10-16, a test holds every
   id to that catalog and to the plain shape). The cheapest known models of
   the kind are named, today's other ids are only counted ("N other models are
   priced and not named here"). "Nothing foreign to mark" is now true: no id
   read from the operator's table reaches the agent. An id the agent names
   itself that the table prices is still accepted (it is the agent's word and
   the table's price). The list ages with the catalog; refreshing it is a
   deliberate edit, not a fetch.
3. **D3: the picture paid for is never thrown away in silence.** When the
   files to replace changed while the picture was made, or something stands
   in the way at the write, the picture is kept in the run's private store
   (`<store>/studio-kept/<id>.picture`, 0600 in a 0700 folder, outside the
   working folder, swept after 30 minutes like the quote). The same id shows a
   new card with the NEW list, said "already paid for"; Generate writes it
   with no new request, no new quote and no budget check (the cost was
   counted when it was paid). Decline or no answer discards it, said. If it
   cannot be kept, the result and the outcome say so. The kept file does not
   survive the app (the quote is in memory): a restart discards it at the next
   sweep, and the person is not told, as the run is gone too.
4. **D4 and A6: the delay is the client's, set where a test can lower it.**
   `Operator.timeout` (300 s by default, `REQUEST_TIMEOUT`) is applied to the
   paid request. A delay after the request left counts the quote and says the
   operator may have charged (`studio_cut`); a test lowers it and proves it.
5. **A4 and A5.** The list is compared by its content at both reads (the
   second pass compared them correctly; no test pinned it against a swap of
   the same length: two do now).
6. **D5.** A redirect (3xx) counts the quote and says it may have charged.
   An unreadable body with no cost says it too, in the sentence the agent
   reads. A cost stated above `COST_FACTOR` (4, pinned by a test) times the
   quote is not believed: the quote is counted (never the figure, never
   less), the result says `cost_overstated`, and the window says so.
7. **D6.** A French sentence of the card read "Seuls les formes": fixed; the
   five other catalogs were read and are right (a test holds the sentence in
   all six).
8. **The last instant.** A file that is new is made beside its name and moved
   with `renameat2(RENAME_NOREPLACE)` (Linux) or `renameatx_np(RENAME_EXCL)`
   (macOS), which never replaces: `Root::write_new_file`. A file that appears
   between the last look and the move is refused by the kernel and said
   ("not written over"), the picture kept. Where the volume has no such
   rename, the name is seen free and a plain rename follows (a window of
   microseconds, as before). A file the person's yes covered is still
   replaced by an ordinary rename: it is theirs, said and agreed, and its
   content is not compared again (a swap of one file's content in the same
   instant is not detected; the list is). On APFS, which ignores case, a file
   named `appicon-1024.png` is the file the plan calls `AppIcon-1024.png`: said
   replaced, replaced, never a twin (replayed on the Mac). Hard links are not
   counted on Windows (one name is assumed there).

## Addendum 2026-11-30: the finishing of the third audit (lot C8.9)

The third audit closed the lot at 9.5 with five low defects. What changes:

1. **D7: a place the system will not let the app write is refused before
   the price.** `Root::unwritable` (descriptors, nothing followed, nothing
   made) asks, for every file of the plan, that the folder which holds it (or
   the first folder of the way that exists) be writable (`faccessat`, which
   also says a read-only volume) and that neither it nor the file in place
   carry an immutable or append-only flag (`st_flags` on macOS, the
   `FS_IOC_GETFLAGS` ioctl on Linux). It is read at the quote, before the
   card, after the yes and at the write, like every other cause of a blocked
   place, with the words "cannot be written" (`Why::ReadOnly`, `Why::Locked`).
   A read-only FILE in a writable folder is not refused: it is replaced by a
   rename. Where the system refuses in the last instant anyway (a folder made
   read-only, a folder at a file's name, a step closed), the branch that said
   "refused" now keeps the picture like the three others: it is said paid for
   and offered again, never thrown away.
2. **D8.** A stated cost above `COST_FACTOR` times the quote is said in the
   sentence the agent reads on a failure too (`operator::OVERSTATED_SAID`,
   one text for a success and a failure), not only in `cost_overstated`.
3. **D9.** `operator::quote_stands_in(estimated, overstated)` is the one rule
   behind `maybe_billed`, the sentence ("may have charged") and the window's
   outcome (`Unconfirmed`). A 200 that holds no picture (no image, an
   unreadable one, plain words) with no cost stated counts the quote and says
   all three; with a cost stated it says none. `may_have_billed` is gone.
4. **D10: the sentence "swept after 30 minutes" is now true.** A picture is
   swept when it is older than a quote lives, or when no live quote of the
   process holds it and it is past a grace of 60 seconds (the instant between
   its writing and its quote). The sweep runs when a picture is kept, at every
   quote (over every store the process has seen) and at the start of the
   app (`maintain_in_background`, which sees every store). The folder of a
   store keeps to `MAX_KEPT_FILES` (32, the quotes' own ceiling) and
   `MAX_KEPT_BYTES` (256 MiB): past them the oldest goes first, what no quote
   holds before what one does. A restart loses the quotes, so what it leaves
   is swept at the next start or quote, within the grace.
5. **D11.** The SHA-256 of a picture is taken when it is received and
   compared when the kept file is read back: a file replaced on disk since
   (by another valid picture too) is not written, the kept file is removed and
   the agent is told to ask again, as for a file that cannot be read.
6. **T1.** A test says directly that nothing is written when the list of
   files to replace changes by one for another while the request is in flight.

The sentence of the card for a blocked place now says "(a folder, a link, a
file, or a read-only or locked place)", in the six languages.
