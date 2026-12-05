import { t } from "../../lib/i18n";
import type { Editor } from "@tiptap/react";
import { IconAddImage } from "central-icons/IconAddImage";
import { IconBold } from "central-icons/IconBold";
import { IconBubbleSparkle } from "central-icons/IconBubbleSparkle";
import { IconBulletList } from "central-icons/IconBulletList";
import { IconChainLink1 } from "central-icons/IconChainLink1";
import { IconChecklist } from "central-icons/IconChecklist";
import { IconCode } from "central-icons/IconCode";
import { IconH1 } from "central-icons/IconH1";
import { IconH2 } from "central-icons/IconH2";
import { IconH3 } from "central-icons/IconH3";
import { IconHighlight } from "central-icons/IconHighlight";
import { IconItalic } from "central-icons/IconItalic";
import { IconNumberedList } from "central-icons/IconNumberedList";
import { IconPlusMedium } from "central-icons/IconPlusMedium";
import { IconSparkle } from "central-icons/IconSparkle";
import { IconStrikeThrough } from "central-icons/IconStrikeThrough";
import type { CentralIconBaseProps } from "central-icons/CentralIconBase";
import {
  type ComponentType,
  type CSSProperties,
  useEffect,
  useReducer,
  useRef,
  useState,
} from "react";
import { type Anchor, useAnchoredPanel } from "./useAnchoredPanel";
import type { RewriteKind } from "../../lib/tauri";
import { askAboutSelection } from "../../lib/ask-selection";
import { docToMarkdown } from "../../lib/note-markdown";
import { normalizeHref } from "./links";
import { passageAtSelection, requestIllustration } from "./noteImageInsert";
import {
  DockedBlockTools,
  DockedImageMenu,
  DockedInsertMenu,
  dockedMenuBottom,
} from "./DockedInsert";

/**
 * The toolbar that follows a selection.
 *
 * By default it is the whole formatting surface: a note is closer to a page
 * of paper than to a document processor, and the markdown input rules
 * (`# `, `- `, `1. `, `[] `, `> `) plus this toolbar buy discoverability
 * without a permanent band across the top of the note. Someone who wants the
 * band turns on "word processor mode" (`FormattingBar`); this toolbar then
 * keeps only the rewrite and "Ask Sub Rosa", so nothing is offered twice. On
 * a phone, docked above the keyboard, it also inserts every block and a
 * picture from wherever the phone has one: there is no `/` palette there.
 *
 * Everything here is a **toggle over the current selection**, grouped the way
 * the hand reaches for them: what the block is, what kind of list it is, and
 * how the characters look. A control is offered only if the file can hold what
 * it produces — there is no underline and no font size, because
 * `docToMarkdown` could not write either one back.
 *
 * The last control is the odd one out: it does not change the selection, it
 * asks a model what the selection could be. What comes back is a revision the
 * user accepts or discards (ADR-0038), which is why this toolbar only ever
 * *starts* a rewrite and never applies one. "Ask Sub Rosa" beside it changes
 * nothing either: it carries the selection to the chat as a quote.
 */

/** The rewrites offered, in the order they are reached for. `translate` and
 * `custom` need something typed, so they open a field instead of running. */
const REWRITES: { kind: RewriteKind; label: string; needsInput?: "language" | "instruction" }[] = [
  { kind: "correct", label: t("Correct spelling and grammar") },
  { kind: "reformulate", label: t("Reformulate") },
  { kind: "shorten", label: t("Make it shorter") },
  { kind: "expand", label: t("Develop it") },
  { kind: "restructure", label: t("Reorganise") },
  { kind: "translate", label: t("Translate to"), needsInput: "language" },
  { kind: "custom", label: t("Do something else"), needsInput: "instruction" },
];

type ToolbarAction = {
  id: string;
  /** Sentence case: it is a label, not a heading. */
  label: string;
  Icon: ComponentType<CentralIconBaseProps>;
  isActive: (editor: Editor) => boolean;
  run: (editor: Editor) => void;
};

const BLOCK_ACTIONS: ToolbarAction[] = [1, 2, 3].map((level) => ({
  id: `h${level}`,
  label: t("Heading {level}", { level }),
  Icon: [IconH1, IconH2, IconH3][level - 1],
  isActive: (editor) => editor.isActive("heading", { level }),
  run: (editor) => {
    editor
      .chain()
      .focus()
      .toggleHeading({ level: level as 1 | 2 | 3 })
      .run();
  },
}));

const LIST_ACTIONS: ToolbarAction[] = [
  {
    id: "bulletList",
    label: t("Bullet list"),
    Icon: IconBulletList,
    isActive: (editor) => editor.isActive("bulletList"),
    run: (editor) => {
      editor.chain().focus().toggleBulletList().run();
    },
  },
  {
    id: "orderedList",
    label: t("Numbered list"),
    Icon: IconNumberedList,
    isActive: (editor) => editor.isActive("orderedList"),
    run: (editor) => {
      editor.chain().focus().toggleOrderedList().run();
    },
  },
  {
    id: "taskList",
    label: t("Task list"),
    Icon: IconChecklist,
    isActive: (editor) => editor.isActive("taskList"),
    run: (editor) => {
      editor.chain().focus().toggleTaskList().run();
    },
  },
];

const MARK_ACTIONS: ToolbarAction[] = [
  {
    id: "bold",
    label: t("Bold"),
    Icon: IconBold,
    isActive: (editor) => editor.isActive("bold"),
    run: (editor) => {
      editor.chain().focus().toggleBold().run();
    },
  },
  {
    id: "italic",
    label: t("Italic"),
    Icon: IconItalic,
    isActive: (editor) => editor.isActive("italic"),
    run: (editor) => {
      editor.chain().focus().toggleItalic().run();
    },
  },
  {
    id: "strike",
    label: t("Strikethrough"),
    Icon: IconStrikeThrough,
    isActive: (editor) => editor.isActive("strike"),
    run: (editor) => {
      editor.chain().focus().toggleStrike().run();
    },
  },
  {
    id: "highlight",
    label: t("Highlight"),
    Icon: IconHighlight,
    isActive: (editor) => editor.isActive("highlight"),
    run: (editor) => {
      editor.chain().focus().toggleHighlight().run();
    },
  },
  {
    id: "code",
    label: t("Code"),
    Icon: IconCode,
    isActive: (editor) => editor.isActive("code"),
    run: (editor) => {
      editor.chain().focus().toggleCode().run();
    },
  },
];

/**
 * Where each group's first control sits in the left-to-right order of the bar,
 * dividers counted, and where the two trailing buttons sit after it. The CSS
 * reads these as `--tool-index` and lands each control a beat after the one to
 * its left, so the entrance ripples across the whole pill rather than
 * restarting inside every group. The groups are a fixed literal, so these are
 * constants rather than something threaded through a render.
 */
const GROUPS = [BLOCK_ACTIONS, LIST_ACTIONS, MARK_ACTIONS];
const GROUP_FIRST_INDEX = GROUPS.map((_, index) =>
  GROUPS.slice(0, index).reduce((count, group) => count + group.length + 1, 0),
);
const TRAILING_INDEX = GROUP_FIRST_INDEX[GROUPS.length - 1] + MARK_ACTIONS.length;

/** A control's place in the bar, for the entrance cascade. */
function toolIndex(index: number): CSSProperties {
  return { "--tool-index": index } as CSSProperties;
}

export type SelectionToolbarProps = {
  editor: Editor;
  /** Where to float, on a pointer device. Ignored when `docked`. */
  position: Anchor;
  /** Pinned above the keyboard instead of floating at the selection. A popover
   * that follows the caret is unusable on a phone: the caret is a few
   * millimetres above a keyboard, which is where the popover would go. */
  docked?: boolean;
  /** How far the on-screen keyboard overlaps the layout viewport. The iOS
   * webview does not resize the window when the keyboard opens, so a bar
   * pinned to `bottom: 0` would sit underneath it. */
  keyboardInset?: number;
  /** Open on the link field rather than the buttons, for the Cmd-K path. */
  linkRequested?: boolean;
  onLinkRequestHandled?: () => void;
  /** Re-measure after a command changes the document under the toolbar. */
  onAfterCommand: () => void;
  /** True while the toolbar owns a focused field — the link address, a target
   * language, an instruction. Focusing any of them blurs the editor, which
   * would otherwise dismiss the toolbar out from under the caret, so the host
   * keeps it mounted for as long as this is true. */
  onFieldOpenChange: (open: boolean) => void;
  /** Start a rewrite of the current selection. The toolbar never applies one. */
  onRewrite: (input: { kind: RewriteKind; targetLanguage?: string; instruction?: string }) => void;
  /** False while the fixed formatting bar is shown ("word processor mode"):
   * the bar already has every format and the link, so this keeps only what
   * the bar has not got, the rewrite and "Ask Sub Rosa". */
  formatting?: boolean;
};

/** Height of the docked bar, so the menu can sit on top of it rather than
 * under the screen. Kept here because the menu is a sibling of the bar, not a
 * child of it. */
const DOCKED_BAR_HEIGHT = 50;

export function SelectionToolbar({
  editor,
  position,
  docked,
  keyboardInset = 0,
  linkRequested,
  onLinkRequestHandled,
  onAfterCommand,
  onFieldOpenChange,
  onRewrite,
  formatting = true,
}: SelectionToolbarProps) {
  const [linkDraft, setLinkDraft] = useState<string | null>(null);
  const [menuOpen, setMenuOpen] = useState(false);
  // Docked only: the blocks, and where a new picture comes from.
  const [dockedMenu, setDockedMenu] = useState<"insert" | "image" | null>(null);
  const [pending, setPending] = useState<(typeof REWRITES)[number] | null>(null);
  const [pendingValue, setPendingValue] = useState("");
  const linkInputRef = useRef<HTMLInputElement>(null);
  const pendingInputRef = useRef<HTMLInputElement>(null);
  const { ref, style } = useAnchoredPanel(position, !docked);
  const menu = useAnchoredPanel(position, !docked && menuOpen);
  const placement = docked
    ? {
        // Over the keyboard it needs no room for the home indicator.
        className: `selection-toolbar note-toolbar-docked${keyboardInset > 0 ? " note-toolbar-over-keyboard" : ""}`,
        style: { bottom: keyboardInset },
      }
    : { className: "selection-toolbar", style };
  const menuBottom = dockedMenuBottom(keyboardInset, DOCKED_BAR_HEIGHT);
  // Docked, the bar stays up while the caret moves, so it follows every
  // change itself: which format is on, and the block under the caret.
  const [, followEditor] = useReducer((tick: number) => tick + 1, 0);
  useEffect(() => {
    if (!docked) return;
    editor.on("transaction", followEditor);
    return () => {
      editor.off("transaction", followEditor);
    };
  }, [docked, editor]);

  useEffect(() => {
    if (!linkRequested) return;
    setLinkDraft(currentHref(editor));
    onLinkRequestHandled?.();
  }, [linkRequested, editor, onLinkRequestHandled]);

  // Keyed on whether the field is open, never on what is in it. Keyed on the
  // draft, the select-on-open below re-selects the whole value after every
  // keystroke, so each new character replaces the one before it and a typed
  // URL comes out one letter long.
  const linkOpen = linkDraft !== null;
  const fieldOpen = linkOpen || pending !== null;

  useEffect(() => {
    onFieldOpenChange(fieldOpen);
  }, [fieldOpen, onFieldOpenChange]);

  useEffect(() => {
    if (!linkOpen) return;
    linkInputRef.current?.focus();
    linkInputRef.current?.select();
  }, [linkOpen]);

  // Same rule as the link field: keyed on whether it is open, never on what is
  // in it, so a keystroke does not re-select the value under the caret.
  useEffect(() => {
    if (!pending) return;
    pendingInputRef.current?.focus();
  }, [pending]);

  function chooseRewrite(entry: (typeof REWRITES)[number]) {
    setMenuOpen(false);
    if (entry.needsInput) {
      setPendingValue("");
      setPending(entry);
      return;
    }
    onRewrite({ kind: entry.kind });
  }

  function commitPending() {
    if (!pending) return;
    const value = pendingValue.trim();
    if (!value) return;
    onRewrite(
      pending.needsInput === "language"
        ? { kind: pending.kind, targetLanguage: value }
        : { kind: pending.kind, instruction: value },
    );
    setPending(null);
  }

  function run(action: ToolbarAction) {
    action.run(editor);
    onAfterCommand();
  }

  function commitLink() {
    const href = normalizeHref(linkDraft ?? "");
    const chain = editor.chain().focus().extendMarkRange("link");
    if (href) {
      chain.setLink({ href }).run();
    } else {
      chain.unsetLink().run();
    }
    setLinkDraft(null);
    onAfterCommand();
  }

  if (pending) {
    return (
      <div
        ref={ref}
        className={`${placement.className} selection-toolbar-link`}
        role="toolbar"
        aria-label={t("Rewrite")}
        style={placement.style}
        onMouseDown={(event) => event.preventDefault()}
      >
        <span className="selection-toolbar-prompt">{pending.label}</span>
        <input
          ref={pendingInputRef}
          type="text"
          value={pendingValue}
          placeholder={
            pending.needsInput === "language" ? t("English") : t("Turn this into a checklist")
          }
          aria-label={pending.label}
          onMouseDown={(event) => event.stopPropagation()}
          onChange={(event) => setPendingValue(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              commitPending();
            }
            if (event.key === "Escape") {
              event.preventDefault();
              setPending(null);
              editor.commands.focus();
            }
          }}
        />
        <button
          type="button"
          onMouseDown={(event) => event.preventDefault()}
          onClick={commitPending}
        >
          {t("Go")}
        </button>
      </div>
    );
  }

  if (linkOpen) {
    return (
      <div
        ref={ref}
        className={`${placement.className} selection-toolbar-link`}
        role="toolbar"
        aria-label={t("Link")}
        style={placement.style}
        // Keeps the click from blurring the editor, which would drop the
        // selection the link is about to be applied to.
        onMouseDown={(event) => event.preventDefault()}
      >
        <input
          ref={linkInputRef}
          type="url"
          value={linkDraft}
          placeholder={t("Paste a link")}
          aria-label={t("Link address")}
          onMouseDown={(event) => event.stopPropagation()}
          onChange={(event) => setLinkDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              commitLink();
            }
            if (event.key === "Escape") {
              event.preventDefault();
              setLinkDraft(null);
              editor.commands.focus();
            }
          }}
        />
        <button type="button" onMouseDown={(event) => event.preventDefault()} onClick={commitLink}>
          {linkDraft.trim() ? t("Apply") : t("Remove")}
        </button>
      </div>
    );
  }

  return (
    <>
      <div
        ref={ref}
        className={placement.className}
        role="toolbar"
        aria-label={t("Format selection")}
        style={placement.style}
        onMouseDown={(event) => event.preventDefault()}
      >
        {docked ? (
          // On a phone this bar is the only way to a block or a picture:
          // there is no palette above a keyboard. First, under the thumb.
          <>
            <button
              type="button"
              data-tool="insert"
              data-active={dockedMenu === "insert" || undefined}
              style={toolIndex(0)}
              onPointerDown={(event) => event.preventDefault()}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => {
                setMenuOpen(false);
                setDockedMenu((open) => (open === "insert" ? null : "insert"));
              }}
              title={t("Insert block")}
              aria-label={t("Insert block")}
              aria-haspopup="menu"
              aria-expanded={dockedMenu === "insert"}
            >
              <IconPlusMedium size={16} />
            </button>
            <button
              type="button"
              data-tool="image"
              data-active={dockedMenu === "image" || undefined}
              style={toolIndex(0)}
              onPointerDown={(event) => event.preventDefault()}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => {
                setMenuOpen(false);
                setDockedMenu((open) => (open === "image" ? null : "image"));
              }}
              title={t("Insert an image")}
              aria-label={t("Insert an image")}
              aria-haspopup="menu"
              aria-expanded={dockedMenu === "image"}
            >
              <IconAddImage size={16} />
            </button>
            <span className="divider" aria-hidden style={toolIndex(0)} />
            <DockedBlockTools editor={editor} onAfterCommand={onAfterCommand} />
          </>
        ) : null}
        {formatting
          ? GROUPS.map((group, index) => (
              <ToolbarGroup
                // The groups are a fixed literal, so the index is a stable identity.
                key={group[0].id}
                actions={group}
                editor={editor}
                onRun={run}
                leadingDivider={index > 0}
                firstIndex={GROUP_FIRST_INDEX[index]}
              />
            ))
          : null}
        {formatting ? (
          <span className="divider" aria-hidden style={toolIndex(TRAILING_INDEX)} />
        ) : null}
        {formatting ? (
          <button
            type="button"
            data-tool="link"
            data-active={editor.isActive("link") || undefined}
            style={toolIndex(TRAILING_INDEX + 1)}
            onPointerDown={(event) => event.preventDefault()}
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => setLinkDraft(currentHref(editor))}
            title={t("Link")}
            aria-label={t("Link")}
          >
            <IconChainLink1 size={16} />
          </button>
        ) : null}
        {formatting ? (
          <span className="divider" aria-hidden style={toolIndex(TRAILING_INDEX + 2)} />
        ) : null}
        <button
          type="button"
          className="selection-toolbar-ai"
          data-tool="rewrite"
          data-active={menuOpen || undefined}
          style={toolIndex(TRAILING_INDEX + 3)}
          onPointerDown={(event) => event.preventDefault()}
          onMouseDown={(event) => event.preventDefault()}
          onClick={() => {
            setDockedMenu(null);
            setMenuOpen((open) => !open);
          }}
          title={t("Rewrite")}
          aria-label={t("Rewrite")}
          aria-expanded={menuOpen}
        >
          <IconSparkle size={16} />
        </button>
        <button
          type="button"
          data-tool="ask"
          style={toolIndex(TRAILING_INDEX + 4)}
          onPointerDown={(event) => event.preventDefault()}
          onMouseDown={(event) => event.preventDefault()}
          onClick={() => {
            const { from, to } = editor.state.selection;
            if (from !== to) askAboutSelection(docToMarkdown(editor.state.doc.cut(from, to)));
          }}
          title={t("Ask Sub Rosa")}
          aria-label={t("Ask Sub Rosa")}
        >
          <IconBubbleSparkle size={16} />
        </button>
      </div>
      {/* Siblings, not children: the docked toolbar scrolls sideways, and a
          menu inside a scroll container is a menu with its corner cut off. */}
      {docked && dockedMenu === "insert" ? (
        <DockedInsertMenu
          editor={editor}
          bottom={menuBottom}
          onDone={() => {
            setDockedMenu(null);
            onAfterCommand();
          }}
          onImage={() => setDockedMenu("image")}
        />
      ) : null}
      {docked && dockedMenu === "image" ? (
        <DockedImageMenu editor={editor} bottom={menuBottom} onDone={() => setDockedMenu(null)} />
      ) : null}
      {menuOpen ? (
        <div
          ref={menu.ref}
          className={docked ? "rewrite-menu rewrite-menu-docked" : "rewrite-menu"}
          role="menu"
          aria-label={t("Rewrite")}
          style={docked ? { bottom: menuBottom } : menu.style}
          onPointerDown={(event) => event.preventDefault()}
          onMouseDown={(event) => event.preventDefault()}
        >
          {REWRITES.map((entry, index) => (
            <button
              key={entry.kind}
              type="button"
              role="menuitem"
              style={{ "--item-index": index } as CSSProperties}
              onPointerDown={(event) => event.preventDefault()}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => chooseRewrite(entry)}
            >
              {entry.label}
              {entry.needsInput ? <span aria-hidden>…</span> : null}
            </button>
          ))}
          {/* Not a rewrite: it adds a picture after the passage, made from a
              prompt the person reads first (ADR-0177). */}
          <span className="rewrite-menu-divider" aria-hidden />
          <button
            type="button"
            role="menuitem"
            style={{ "--item-index": REWRITES.length } as CSSProperties}
            onPointerDown={(event) => event.preventDefault()}
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => {
              setMenuOpen(false);
              const { passage, pos } = passageAtSelection(editor);
              requestIllustration(editor, { kind: "passage", passage, pos });
            }}
          >
            {t("Illustrate this passage")}
          </button>
        </div>
      ) : null}
    </>
  );
}

function ToolbarGroup({
  actions,
  editor,
  onRun,
  leadingDivider,
  firstIndex,
}: {
  actions: ToolbarAction[];
  editor: Editor;
  onRun: (action: ToolbarAction) => void;
  leadingDivider: boolean;
  /** Place of this group's first action in the bar; the divider precedes it. */
  firstIndex: number;
}) {
  return (
    <>
      {leadingDivider ? (
        <span className="divider" aria-hidden style={toolIndex(firstIndex - 1)} />
      ) : null}
      {actions.map((action, index) => (
        <button
          key={action.id}
          type="button"
          // Named so the stylesheet can give a control its own colour where the
          // colour is not a matter of taste: the highlighter wears its wash.
          data-tool={action.id}
          data-active={action.isActive(editor) || undefined}
          style={toolIndex(firstIndex + index)}
          // Both, and on purpose: preventing the mouse event is what keeps a
          // desktop click from blurring the editor, and preventing the pointer
          // event is what keeps a tap from doing the same on iOS, where the
          // focus move happens before any mouse event is synthesised.
          onPointerDown={(event) => event.preventDefault()}
          onMouseDown={(event) => event.preventDefault()}
          onClick={() => onRun(action)}
          title={action.label}
          aria-label={action.label}
        >
          <action.Icon size={16} />
        </button>
      ))}
    </>
  );
}

function currentHref(editor: Editor): string {
  const href = editor.getAttributes("link").href;
  return typeof href === "string" ? href : "";
}
