/**
 * The fixed formatting bar of "word processor mode": a row across the top of
 * the note, for people who would rather see their tools than summon them.
 *
 * It is optional on purpose. The selection toolbar, the `/` palette and the
 * markdown shortcuts already reach everything here, and a permanent band
 * costs a note its quiet; someone who writes long documents gets the bar
 * back with one toggle, remembered for every note. While it is on, the
 * floating toolbar keeps only what this bar has not got (the rewrite and
 * "Ask Sub Rosa"), so no control is ever shown twice.
 *
 * Every control writes something the file can hold
 * (`spec/note-controls-must-serialize.md`): no underline, no font, no colour,
 * no text alignment.
 */

import { type Editor, useEditorState } from "@tiptap/react";
import type { CentralIconBaseProps } from "central-icons/CentralIconBase";
import { IconAddImage } from "central-icons/IconAddImage";
import { IconArrowRedoDown } from "central-icons/IconArrowRedoDown";
import { IconArrowUndoUp } from "central-icons/IconArrowUndoUp";
import { IconBold } from "central-icons/IconBold";
import { IconBulletList } from "central-icons/IconBulletList";
import { IconChainLink1 } from "central-icons/IconChainLink1";
import { IconChecklist } from "central-icons/IconChecklist";
import { IconCircleInfo } from "central-icons/IconCircleInfo";
import { IconCode } from "central-icons/IconCode";
import { IconCodeLines } from "central-icons/IconCodeLines";
import { IconHighlight } from "central-icons/IconHighlight";
import { IconImages1 } from "central-icons/IconImages1";
import { IconItalic } from "central-icons/IconItalic";
import { IconNumberedList } from "central-icons/IconNumberedList";
import { IconOpenQuote1 } from "central-icons/IconOpenQuote1";
import { IconStrikeThrough } from "central-icons/IconStrikeThrough";
import { IconTable } from "central-icons/IconTable";
import { type ComponentType, useRef, useState } from "react";
import { t } from "../../lib/i18n";
import { CALLOUT_KINDS } from "../../lib/note-markdown";
import { applyBlockEntry, BLOCK_ENTRIES } from "./blockCatalog";
import { CALLOUT_ICONS, calloutLabel } from "./blockViews";
import { insertImageFromFile, requestGalleryImage } from "./noteImageInsert";
import { NoteMenu } from "./NoteMenu";
import { TABLE_ACTIONS, canRunTableAction, runTableAction } from "./tableActions";

type Tool = {
  id: string;
  label: string;
  Icon: ComponentType<CentralIconBaseProps>;
  isActive?: (editor: Editor) => boolean;
  run: (editor: Editor) => void;
  can?: (editor: Editor) => boolean;
};

const MARKS: Tool[] = [
  {
    id: "bold",
    label: t("Bold"),
    Icon: IconBold,
    isActive: (editor) => editor.isActive("bold"),
    run: (editor) => editor.chain().focus().toggleBold().run(),
  },
  {
    id: "italic",
    label: t("Italic"),
    Icon: IconItalic,
    isActive: (editor) => editor.isActive("italic"),
    run: (editor) => editor.chain().focus().toggleItalic().run(),
  },
  {
    id: "strike",
    label: t("Strikethrough"),
    Icon: IconStrikeThrough,
    isActive: (editor) => editor.isActive("strike"),
    run: (editor) => editor.chain().focus().toggleStrike().run(),
  },
  {
    id: "highlight",
    label: t("Highlight"),
    Icon: IconHighlight,
    isActive: (editor) => editor.isActive("highlight"),
    run: (editor) => editor.chain().focus().toggleHighlight().run(),
  },
  {
    id: "code",
    label: t("Code"),
    Icon: IconCode,
    isActive: (editor) => editor.isActive("code"),
    run: (editor) => editor.chain().focus().toggleCode().run(),
  },
];

const LISTS: Tool[] = [
  {
    id: "bulletList",
    label: t("Bullet list"),
    Icon: IconBulletList,
    isActive: (editor) => editor.isActive("bulletList"),
    run: (editor) => editor.chain().focus().toggleBulletList().run(),
  },
  {
    id: "orderedList",
    label: t("Numbered list"),
    Icon: IconNumberedList,
    isActive: (editor) => editor.isActive("orderedList"),
    run: (editor) => editor.chain().focus().toggleOrderedList().run(),
  },
  {
    id: "taskList",
    label: t("Task list"),
    Icon: IconChecklist,
    isActive: (editor) => editor.isActive("taskList"),
    run: (editor) => editor.chain().focus().toggleTaskList().run(),
  },
];

const BLOCKS: Tool[] = [
  {
    id: "blockquote",
    label: t("Quote"),
    Icon: IconOpenQuote1,
    isActive: (editor) => editor.isActive("blockquote"),
    run: (editor) => editor.chain().focus().toggleBlockquote().run(),
  },
  {
    id: "codeBlock",
    label: t("Code block"),
    Icon: IconCodeLines,
    isActive: (editor) => editor.isActive("codeBlock"),
    run: (editor) => editor.chain().focus().toggleCodeBlock().run(),
  },
  {
    id: "table",
    label: t("Insert a table"),
    Icon: IconTable,
    can: (editor) => !editor.isActive("table"),
    run: (editor) => {
      const entry = BLOCK_ENTRIES.find((candidate) => candidate.id === "table");
      if (entry) applyBlockEntry(entry, editor);
    },
  },
];

const HISTORY: Tool[] = [
  {
    id: "undo",
    label: t("Undo"),
    Icon: IconArrowUndoUp,
    can: (editor) => editor.can().undo(),
    run: (editor) => editor.chain().focus().undo().run(),
  },
  {
    id: "redo",
    label: t("Redo"),
    Icon: IconArrowRedoDown,
    can: (editor) => editor.can().redo(),
    run: (editor) => editor.chain().focus().redo().run(),
  },
];

type Style = "paragraph" | "h1" | "h2" | "h3";

function currentStyle(editor: Editor): Style | "" {
  for (const level of [1, 2, 3] as const) {
    if (editor.isActive("heading", { level })) return `h${level}`;
  }
  return editor.isActive("paragraph") ? "paragraph" : "";
}

function applyStyle(editor: Editor, style: Style) {
  const chain = editor.chain().focus();
  if (style === "paragraph") chain.setParagraph().run();
  else chain.setHeading({ level: Number(style.slice(1)) as 1 | 2 | 3 }).run();
}

/** Keeps a click on the bar from taking the caret out of the note. */
function keepFocus(event: React.MouseEvent | React.PointerEvent) {
  event.preventDefault();
}

function ToolButton({ tool, editor }: { tool: Tool; editor: Editor }) {
  const active = tool.isActive?.(editor) ?? false;
  return (
    <button
      type="button"
      data-tool={tool.id}
      data-active={active || undefined}
      aria-pressed={tool.isActive ? active : undefined}
      disabled={tool.can ? !tool.can(editor) : false}
      title={tool.label}
      aria-label={tool.label}
      onPointerDown={keepFocus}
      onMouseDown={keepFocus}
      onClick={() => tool.run(editor)}
    >
      <tool.Icon size={16} aria-hidden="true" />
    </button>
  );
}

export function FormattingBar({
  editor,
  onRequestLink,
}: {
  editor: Editor;
  /** Opens the link field of the selection toolbar, which owns it. */
  onRequestLink: () => void;
}) {
  // Re-rendered on every transaction, so active states follow the caret.
  useEditorState({ editor, selector: ({ transactionNumber }) => transactionNumber });
  const imageRef = useRef<HTMLButtonElement>(null);
  const calloutRef = useRef<HTMLButtonElement>(null);
  const [menu, setMenu] = useState<"image" | "callout" | null>(null);
  const style = currentStyle(editor);
  const table = editor.isActive("table");

  return (
    <div className="note-format-bar" role="toolbar" aria-label={t("Formatting")}>
      <select
        className="note-format-style"
        aria-label={t("Paragraph style")}
        value={style}
        onChange={(event) => applyStyle(editor, event.target.value as Style)}
      >
        {style === "" ? <option value="">{t("Mixed")}</option> : null}
        <option value="paragraph">{t("Text")}</option>
        <option value="h1">{t("Heading {level}", { level: 1 })}</option>
        <option value="h2">{t("Heading {level}", { level: 2 })}</option>
        <option value="h3">{t("Heading {level}", { level: 3 })}</option>
      </select>
      <span className="divider" aria-hidden="true" />
      {MARKS.map((tool) => (
        <ToolButton key={tool.id} tool={tool} editor={editor} />
      ))}
      <button
        type="button"
        data-tool="link"
        data-active={editor.isActive("link") || undefined}
        aria-pressed={editor.isActive("link")}
        title={t("Link")}
        aria-label={t("Link")}
        onPointerDown={keepFocus}
        onMouseDown={keepFocus}
        onClick={onRequestLink}
      >
        <IconChainLink1 size={16} aria-hidden="true" />
      </button>
      <span className="divider" aria-hidden="true" />
      {LISTS.map((tool) => (
        <ToolButton key={tool.id} tool={tool} editor={editor} />
      ))}
      <span className="divider" aria-hidden="true" />
      {BLOCKS.map((tool) => (
        <ToolButton key={tool.id} tool={tool} editor={editor} />
      ))}
      <button
        ref={imageRef}
        type="button"
        data-tool="image"
        title={t("Insert an image")}
        aria-label={t("Insert an image")}
        aria-haspopup="menu"
        aria-expanded={menu === "image"}
        onPointerDown={keepFocus}
        onMouseDown={keepFocus}
        onClick={() => setMenu((open) => (open === "image" ? null : "image"))}
      >
        <IconAddImage size={16} aria-hidden="true" />
      </button>
      <button
        ref={calloutRef}
        type="button"
        data-tool="callout"
        data-active={editor.isActive("callout") || undefined}
        title={t("Insert a callout")}
        aria-label={t("Insert a callout")}
        aria-haspopup="menu"
        aria-expanded={menu === "callout"}
        onPointerDown={keepFocus}
        onMouseDown={keepFocus}
        onClick={() => setMenu((open) => (open === "callout" ? null : "callout"))}
      >
        <IconCircleInfo size={16} aria-hidden="true" />
      </button>
      {table ? (
        <>
          <span className="divider" aria-hidden="true" />
          <fieldset className="note-format-group" aria-label={t("Table")}>
            {TABLE_ACTIONS.map((action) => (
              <button
                key={action.id}
                type="button"
                data-tool={action.id}
                title={action.label}
                aria-label={action.label}
                disabled={!canRunTableAction(editor, action)}
                onPointerDown={keepFocus}
                onMouseDown={keepFocus}
                onClick={() => runTableAction(editor, action)}
              >
                <action.Icon size={16} aria-hidden="true" />
              </button>
            ))}
          </fieldset>
        </>
      ) : null}
      <span className="note-format-spacer" />
      {HISTORY.map((tool) => (
        <ToolButton key={tool.id} tool={tool} editor={editor} />
      ))}
      <NoteMenu
        anchorRef={imageRef}
        open={menu === "image"}
        onClose={() => setMenu(null)}
        label={t("Insert an image")}
        entries={[
          {
            id: "file",
            label: t("From a file"),
            Icon: IconAddImage,
            run: () => void insertImageFromFile(editor),
          },
          {
            id: "gallery",
            label: t("From the gallery"),
            Icon: IconImages1,
            run: () => requestGalleryImage(editor),
          },
        ]}
      />
      <NoteMenu
        anchorRef={calloutRef}
        open={menu === "callout"}
        onClose={() => setMenu(null)}
        label={t("Insert a callout")}
        entries={CALLOUT_KINDS.map((kind) => ({
          id: kind,
          label: calloutLabel(kind),
          Icon: CALLOUT_ICONS[kind],
          run: () => {
            if (editor.isActive("callout")) {
              editor.chain().focus().updateAttributes("callout", { kind }).run();
            } else {
              editor.chain().focus().wrapIn("callout", { kind }).run();
            }
          },
        }))}
      />
    </div>
  );
}
