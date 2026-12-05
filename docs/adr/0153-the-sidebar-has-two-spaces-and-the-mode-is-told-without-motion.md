# ADR-0153: the sidebar has two spaces, and the mode is told without motion

Status: accepted (lot X2, 2026-12-01)

## Context

Code mode (ADR-0090) is a property of a chat: a working folder whose changes
are reviewed. Chats in Code mode and ordinary chats shared one list, so work
on a folder was lost among conversations, and nothing in the window said which
kind of work the person was in. Morgan asked for a Chat | Code switch at the
top of the desktop sidebar, a shortcut, an elegant effect and a mode that is
recognised at a glance.

## Decision

1. **A space is a view, never data.** The choice is `os-june:space` in the
   device's storage and `data-space` on the document root. It is not
   synchronised and not a column of a chat. Changing it sends no command that
   writes (a test lists them) and converts no chat. A chat in Code mode stays an
   ordinary chat.
2. **What each space lists.** The Chat space lists the chats whose Code mode is
   off. The Code space lists the working folders and, under each, the chats whose
   Code mode is on, asked of Rust's record (`code_review_status`) for the chats
   that have a folder, never guessed from the folder. The places (Notes, Studio,
   Library...) stay in both. The team's place (lot C7.6) is one component
   (`code-space-team.tsx`) that renders nothing until the P7 stack is merged:
   no placeholder content.
3. **The mode is told without motion.** A teal accent (`--code-accent` for
   shapes, 3:1; `--code-accent-ink` for text, 4.5:1, in both themes, never
   derived from the Appearance accent, far in hue from the gold the Chat space
   keeps), the icon and the title of the space, a tint of the sidebar
   (`--code-tint`: 5 % in the light theme, 8 % in the dark, the same step of
   about 1.06:1 over the plain sidebar, second pass), the composer's border.
   `src/test/code-space-accent.test.ts` holds the numbers on three reference
   grounds, and `code-space-accent-appearance.test.ts` on every ground the
   seven Appearance accents draw, in both themes.
4. **The only motion is seen on a pointer change.** The indicator slides in
   200 ms; the content leaves in 120 ms and enters in 180 ms, 10 px toward the
   side of the space chosen, `--sr-ease-out`, no bounce. A change by keyboard is
   immediate (a gesture repeated by key is never animated), and so is every
   change under `prefers-reduced-motion`; the fixed marks stay.
5. **The shortcut** is ⌥⌘← (Chat) and ⌥⌘→ (Code); Alt Shift ← and → elsewhere
   (changed 2026-12-03, X2 pass 5: Ctrl Alt arrows turn the screen under the
   graphics drivers of Intel machines, and Ctrl Shift arrows select by word in
   every Windows and Linux text field, so each was refused). It acts
   with the focus in the message box (no field uses the chord), is in each
   button's tooltip and in the shortcuts sheet. Alt Shift can still be taken
   first by the keyboard layout switch (see the final addendum, where the risk
   and the chord to fall back on are written); the switch is the way then.
6. **The fork of a chat in Code mode** (the defect of C4.1b, ADR-0146 fourth
   pass). The runtime makes the branch in its run's own home; the list of chats
   reads the two homes only, so the window failed before Rust was told. The
   window now asks `hermes_bridge_sessions` for `branchesOf` the source chat;
   Rust answers from that chat's own runtime (or its imported home), cut to the
   sessions whose parent is the source, and falls back to the two homes for any
   other chat. The general list is unchanged and still never reads a run's home
   (`the_list_of_chats_never_reads_a_runs_home`).
7. **The phone** has no sidebar and no switch. It keeps its Code runs screens
   (supervision, C6.3) and tells the space as the desktop does: the same
   `CodeSpaceMark` (the icon and the title "Code"), the same two accent tokens
   (a tinted, underlined header, the title, the back link and the phase in the
   accent's ink), no motion of its own. A phone is a place where a run is read
   and answered, not one where a space is chosen.

## Consequences

- A fork of a chat in Code mode reaches `code_meeting_branched`, where a meeting
  chat's fork inherits its origin.
- A fork of a chat in Code mode, or of a meeting's chat that has a runtime of
  its own, receives its next messages (see the addendum below).
- The Code space shows chats in Code mode only; a run started by the code CLI
  without a chat has no row (it has nothing to open).
- No real hardware check, and no check of the Windows and Linux chord.

## Alternatives rejected

- A space stored on the chat, or in the synchronised settings: it would make a
  view into data.
- Accent derived from `--brand`: the Appearance wheel would recolour the mode.
- A slide on keyboard changes: seen dozens of times a day, it only slows.

## Addendum 2026-12-02: a fork of a chat in Code mode follows its source's run

The first pass opened the fork and left its next messages failing, because they
were routed to the mode's runtime, which does not hold the fork's session (it
is in the run's home). That was a limit, not a choice. It is gone.

**A fork is a chat of its source's run.** ADR-0127 gives a chat in Code mode a
runtime of its own, in a home of its own, for its run; ADR-0090 keeps the review
(folder, base, changes) on that run; ADR-0146 keeps a meeting's chat on a
runtime that reads its spec alone. Giving the fork a runtime of its own would
have taken a second of the two places (`MAX_CODE_RUNTIMES`), moved its
conversation out of the run's home, and split one run's changes between two
runs. Routing it to its source's runtime keeps every property by construction:
the same home (so the same folder trust file, the same rules plugin, the same
jail profile and egress proxy), the same run (so the same changes to review),
and the same secret hold (the proxy holds a home as soon as any session of it
is marked).

- **The record.** The window tells Rust of every fork before it opens it
  (`code_meeting_branched`). When the source is in Code mode, Rust writes one
  small file in `code-branches/` of the app's data folder, outside every jail:
  the fork, its source (the first chat of the lineage, never a chain) and the
  run. It is believed only while the source's record still names that run; when
  Code mode stops or the run changes, the fork is an ordinary chat again. At
  most 16 forks per run; one more is refused in words (`code_branch_limit`).
- **What it reaches.** `code_runtime_connect` and the reads of its conversation
  (`route_for`) resolve the fork to its source, so a message goes to, and an
  answer comes from, the runtime that holds it. The review commands (status,
  changes, keep, revert, hunk, folder trust) read the source's record: a fork
  shows the mode and the folder of its source, and what it changes is the run's
  changes. Turning Code mode off from a fork turns it off for the run, and
  starting it on another folder from a fork is refused (change it from the
  source). The service answers `run_for(fork)` with the source's run, and the
  plugin's calls reach it by lineage (a fork's parent is its source).
- **The conversation survives the run's home.** The run's home goes back to the
  sandboxed home when Code mode stops, and is made again from it. Both moves now
  carry the forks the app recorded for the run (`take_in_with_branches`,
  `give_back_with_branches`): a fork made in the run is admitted like a
  compression (a new id that hangs from a given one) and refused, with its
  export archived, if it names another parent. Without the record a fork would
  be lost with the home.
- **The list.** A fork lives in the run's home, which the list of chats never
  reads. The first page of the list adds the forks the app recorded for a
  followed run (`with_followed_branches`), asked of that run's runtime and cut
  to the recorded ids: no other session of that home is ever listed. The two
  homes' merge (`merged_sessions`) is unchanged and its alarm test stands.
- **Rejected.** A runtime per fork (a place, a home and a take in each; a run
  split in two). A review record per fork (the run's changes shown twice, and
  two chats to keep or revert them). Deriving the fork from the runtime's own
  database (a jail-writable file naming who follows a run).
- **Still open.** The run bar's budget and the budget guard read a chat's own
  run rows (`code_run_guard`, `latest_for_session`): a fork shows no budget of
  its own, but its calls are the run's and spend against the run's guard by
  lineage. The phone supervises runs, never forks. No real hardware check.

## Addendum 2026-12-02: third pass, what an independent audit found, and what changed

An audit of the second pass (8.6 of 10, four medium defects) is answered here.
None of it changes the decision: the two spaces are a view, and the mode is
told by what does not move.

- **The change of space is announced.** A polite status region (`role="status"`,
  `aria-live="polite"`) inside the switch says "Chat space" or "Code space" at
  every change, by pointer and by key, and nothing at mount. It is clipped, never
  drawn, and its sentences go through `t()` in the six languages.
- **The keyboard gesture is immediate everywhere.** A change by key swaps the
  content at once, and now the indicator too (`data-via="keyboard"` stops its
  transition): a gesture repeated by key is never animated, so the mark and the
  content agree. Reduced motion still stops every motion.
- **The shortcut has places where it sleeps.** It is off in Settings (the switch
  is not on screen), under a modal surface (`openModalCount()`, the page behind a
  dialog is not the person's to change), and while an input method composes
  (`isComposing`: the arrows move inside the composition). It still works with
  the focus in the message box. The unchosen option has a hover state, for a
  pointer that hovers only.
- **The tint is seen.** The tint (5 % light, 8 % dark) read 1.06:1 and 1.07:1
  over the plain surface, too faint to tell a mode. It is 10 % light and 13 %
  dark, 1.12:1 and 1.13:1 at the worst of the seven Appearance accents, on the
  sidebar and on the phone's header, held by a test at 1.10:1.
- **The phone's mark is aligned and keeps its title.** The icon and the title
  "Code runs" sit on the same line as the back link and the action (a line box
  had put them 2 px higher), and the heading keeps its own words beside the icon.
- **A switch writes nothing, as an allowlist.** The test that spies the bridge
  now names the commands a switch may send (reads only), so a command nobody
  thought of fails by being new, where a list of forbidden ones could not.

What stays open: nothing here was seen on a real screen or a real iPhone, and a
fork has still never been played with a real Hermes runtime.

## Addendum 2026-12-02: fourth pass, stopping from a fork is said first, and the wiring is held by types

A second independent audit (9.2) found two medium defects and a handful of low
ones. None of it changes the decision.

- **Stopping from a fork is asked, in words.** A fork shares its source's run
  (addendum above), so "Turn Code mode off" from a fork stops the run of the
  chat it came from, which then leaves Code mode too. The person was not told.
  `code_review_status` and `code_review_changes` now carry `fromFork` (the chat
  asked is not the chat that serves it, `from_fork_in`), and from a fork the
  button opens a confirmation (`ConfirmDialog`, so `useModalFocus` owns the
  keys and the focus) that says what stops: "Turning Code mode off stops that
  run, so the original chat leaves Code mode too. Its messages and your files
  stay as they are." Cancelling sends nothing. The sentence is in the six
  languages. From the chat itself nothing is asked: the button is unchanged.
- **The wiring is typed, then tested.** `connect`'s five questions to the app,
  the hand over and the stop took two ids and three homes as plain text and
  paths, so a swap compiled and only showed in what a person's chat did. The
  two ids are `RunId` and `SessionId`, the three homes are one `Homes` value,
  and each home is read under its own reader through `readers_of` and
  `reader_for`. `AppEnv` holds the logic over four small `AppParts` (data
  folder, database, the run the service follows, a runtime to start), so a test
  runs the real `is_meeting_chat`, `followed_run`, `home_of`, `record_mark`,
  `start` and the check before a branch on a real database in a folder of its
  own. `tauri::test::mock_app` was not an option: `AppHandle` is the real
  runtime's in some forty signatures here, and `followed_run`, `ensure_live` and
  `repositories` take it. What is left unprotected is `Live`, one line per
  method, whose swap the types now refuse to compile.
- **A check is a check by what is said.** `code_meeting_branched` took a missing
  `branchSessionId` for the check made before the runtime forks, so a serialiser
  that dropped the field would have turned a recording into a check that
  records nothing. The request now says `checkOnly: true` for the check, and a
  request that is neither a check nor a recording of a named branch, or both,
  is refused (`branched_kind`). No command was added: `lib.rs` is held at its
  size.
- **The 17th branch has a race, and it is written here.** The limit is checked
  before the runtime forks and again by `adopt`. Two forks made at once from two
  windows can both pass the first check, and `adopt` refuses the second one
  after the runtime made it, leaving a session in the run's home that nothing
  owns. A lock cannot span the window's two calls and the runtime's fork between
  them, and the cost (a stray session in a home that goes back to the sandboxed
  home when Code mode stops) does not justify a reservation protocol. Rare, and
  refused in words.
- **The closed list is of registered commands.** The test that said a run is
  started and stopped by two gestures read the text of `mod.rs`. It now reads the
  commands the app registers (`code_review::*` in the handler list) against a
  table that places each one (starts, stops, neither), so a review command added
  or renamed fails until it is placed.
- **Smaller.** The announcement says "Espacio Código", "Spazio Codice" and
  "Espaço Código", as the button does. `Sidebar.tsx` gave 130 lines to two new
  files (the pinned-session helpers, the preview states of the sidebar). The
  web client's suite waits for what it shows, with a ceiling no machine reaches.

What stays open: nothing here was seen on a real screen or a real iPhone.

## Addendum 2026-12-03: final pass, the Alt Shift risk is written, the glue is run, and the tests say how they kill

The last independent audit closed the lot at 9.5 with four low defects. None of
it changes the decision.

### The risk of Alt Shift off the Mac, and the chord to fall back on

The chord Alt Shift with an arrow was chosen because the two others are worse
(Ctrl Alt turns the screen under Intel graphics drivers, Ctrl Shift selects by
word in every text field of Windows and Linux). It is a compromise, and its
risk is this:

- **Windows.** When two keyboard layouts are installed, Alt Shift is the
  system's own shortcut to change layout (Settings, Time and language, Typing,
  Advanced keyboard settings, Language bar hot keys). Microsoft does not
  document when it fires. Reports describe it as firing on release, which
  would leave an arrow pressed between the two keys unharmed, but that was
  neither proved from a source of Microsoft's nor measured here. Alt Shift with
  an arrow is documented only as moving a Start tile or a taskbar icon that has
  the focus, which does nothing in the window.
- **Linux.** GNOME and KDE bind no Alt Shift arrow by default. The XKB option
  `grp:alt_shift_toggle` (usual for Russian, Greek and other layouts) changes
  the layout on Alt Shift, and may do so before the arrow arrives.
- **If the risk is real**, the chord to fall back on is Ctrl PageUp and
  Ctrl PageDown: no text selection, no layout switch. It has to be checked
  against the tab shortcuts of the webview first, or the chord made
  configurable. It is not adopted now, because nothing shows the risk is real
  and each alternative costs a chord that a field already uses.
- **Who checks.** Nobody has pressed it on a PC with two layouts. The test is
  in the person's list of trials (the Windows trial, step 9, and the space
  trial, step 4, for Linux with `grp:alt_shift_toggle`), with what to note and
  the fallback.
- The keyboard off the Mac is now run end to end: the window says it is
  Windows or Linux, and the real sidebar and the real sheet read their own
  platform with no argument given by hand (`code-space.test.tsx`, "the keyboard
  on Windows" and "on Linux"). It holds that the chord is Alt Shift and
  nothing else (Super in it, the Mac's chord, a Ctrl held, a lone modifier),
  that the page's default is taken, and that the tooltips and the sheet name
  the chord that is read.

### The glue of the running app is run, for what can be

A command takes the app's handle, which only a running app has. Rather than
read the text of its lines (a test that kills a mutant by saying what a line
says), the data folder is now the one thing the handle brings, and everything
after it is given to a function a test calls:

- `code_review_status` and `code_review_changes` each read the app's data
  folder once and call `load_status(&base, session_id)`: the store of that chat
  (refused when blank), its record, and the status told from that record with
  `told_fork_in`. The test runs it on a folder of its own (`from_fork` for an
  active fork only, the source and another chat not told, the record read for
  the chat asked, a blank chat refused).
- `take_in` and `give_back` take what they need from the app through a `Seam`
  (the table of both homes' readers, the admin script over a Python and that
  table). `take_in_via` and `give_back_via` hold everything else, including
  the guard of the give back (nothing prepared, asked or moved for a home that
  took no conversation in, by the mark of the take in). The tests give a seam
  of their own and check the homes the readers were asked for, the Python and
  the table the admin script was made over, a table never emptier than asked,
  and that readers or preparations that fail end the hand over before any home
  is asked.
- What stays unrun is one line per command (`data_dir(&app)?`, the call of
  `load_status`) and the two lines of `Seam::of`. They are held by reading, and
  counted as such below.

### What a test kills, said apart

A mutant can be killed two ways, and the two are no longer added together:

- **by execution**: a test runs the changed code and fails on its behaviour;
- **by reading**: a test reads the text of the source (`include_str!`) and
  fails because a line is no longer there. It holds what a line says and
  nothing else: a rewrite that means the same fails it, and a fault on a line
  not listed passes it.

The tests that kill by reading are named, so the number is not inflated:
`the_two_commands_that_report_a_status_read_it_through_one_function`
(`code_review/branch_tests.rs`) and
`the_glue_of_the_running_app_says_what_it_is_held_to_say`
(`hermes_bridge/code_runtime_wiring_tests.rs`). The pass-5 report said that no
mutant survived; that was true of the two kinds added together and false of
execution alone (M1 to M4, M7 and M9 survived execution). The final campaign
counts them apart: 17 Rust and 13 TypeScript mutants killed by execution
(M1 to M4, M7, M9 and K2, K5, K6, K7 among them, none of which a test ran
before), and 7 Rust mutants killed by reading only (the unrunnable line of
each command, and the lines of `Seam::of` and of the give back's preparation).
Ten more killed by reading come from pass 5 and were not rerun. The full
report is `_pilot/x2/rapport-fin.md`.

What stays open: the chord on a real PC with two layouts, and on Linux with
`grp:alt_shift_toggle`; nothing here was seen on a real screen or a real
iPhone.

## Addendum 2026-12-05: the team's place is wired

With the P7 stack merged (lots C7.5 to C7.7), `CODE_SPACE_TEAM` in
`code-space-team.tsx` is `TeamSpaceEntry`: the team's place in the Code space
says what this window's team turns are doing now, read from the window's own
turn state (`useTeamTurnState`), and draws nothing while no turn is asked of
the window, so point 2's "no placeholder content" still holds. The place does
not list the teams nor open one: a team is started, followed and stopped from
its chat's dock (the Team tab), which needs the chat's session to find its
mandate, and the sidebar has none. Listing a folder's teams would need a
command that reads every mandate's loop; it was left out of the merge.
