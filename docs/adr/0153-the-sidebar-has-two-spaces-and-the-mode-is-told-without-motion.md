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
   keeps), the icon and the title of the space, a 5 % tint of the sidebar, the
   composer's border. `src/test/code-space-accent.test.ts` holds the numbers.
4. **The only motion is seen on a pointer change.** The indicator slides in
   200 ms; the content leaves in 120 ms and enters in 180 ms, 10 px toward the
   side of the space chosen, `--sr-ease-out`, no bounce. A change by keyboard is
   immediate (a gesture repeated by key is never animated), and so is every
   change under `prefers-reduced-motion`; the fixed marks stay.
5. **The shortcut** is ⌥⌘← (Chat) and ⌥⌘→ (Code); Ctrl Alt elsewhere. It acts
   with the focus in the message box (no field uses the chord), is in each
   button's tooltip and in the shortcuts sheet. On Linux a desktop may take
   Ctrl Alt arrows first; the switch is the way then.
6. **The fork of a chat in Code mode** (the defect of C4.1b, ADR-0146 fourth
   pass). The runtime makes the branch in its run's own home; the list of chats
   reads the two homes only, so the window failed before Rust was told. The
   window now asks `hermes_bridge_sessions` for `branchesOf` the source chat;
   Rust answers from that chat's own runtime (or its imported home), cut to the
   sessions whose parent is the source, and falls back to the two homes for any
   other chat. The general list is unchanged and still never reads a run's home
   (`the_list_of_chats_never_reads_a_runs_home`).
7. **The phone** has no sidebar and no switch. It keeps its Code runs screens
   (supervision, C6.3), unchanged.

## Consequences

- A fork of a chat in Code mode reaches `code_meeting_branched`, where a meeting
  chat's fork inherits its origin.
- **What remains.** A fork of an ordinary chat in Code mode is opened, but its
  follow-up messages are routed to the mode's runtime, which does not hold the
  fork's session (it lives in the run's home): the send fails and says so. A
  fork of a meeting chat is refused at its next send (no runtime of its own).
  Giving a fork its parent's runtime is a decision of its own (it touches the
  runtime registry and Auto's record) and is left open.
- The Code space shows chats in Code mode only; a run started by the code CLI
  without a chat has no row (it has nothing to open).
- No real hardware check, and no check of the Windows and Linux chord.

## Rejected

- A space stored on the chat, or in the synchronised settings: it would make a
  view into data.
- Accent derived from `--brand`: the Appearance wheel would recolour the mode.
- A slide on keyboard changes: seen dozens of times a day, it only slows.
