import { NodeSelection } from "@tiptap/pm/state";
import type { Editor } from "@tiptap/react";
import type { CentralIconBaseProps } from "central-icons/CentralIconBase";
import { IconCamera1 } from "central-icons/IconCamera1";
import { IconFiles } from "central-icons/IconFiles";
import { IconImageSparkle } from "central-icons/IconImageSparkle";
import { IconImages1 } from "central-icons/IconImages1";
import { IconImages2 } from "central-icons/IconImages2";
import type { ComponentType, CSSProperties } from "react";
import { t } from "../../lib/i18n";
import {
  applyBlockEntry,
  BLOCK_ENTRIES,
  type BlockEntry,
  type BlockGroup,
  blockGroupLabel,
} from "./blockCatalog";
import { canRunTableAction, inTable, runTableAction, TABLE_ACTIONS } from "./tableActions";
import {
  insertImageFromFile,
  requestGalleryImage,
  requestIllustration,
  requestPhoto,
} from "./noteImageInsert";

/**
 * What the phone's docked bar inserts, since there is no `/` palette above a
 * keyboard: every block of the catalog, read from `BLOCK_ENTRIES` rather than
 * restated, so a block the palette offers is never missing here.
 *
 * Pictures are the one place the phone differs. The catalog's three picture
 * entries (a file, the gallery, a generated one) become one "Image" entry,
 * and the bar's own image button, both opening the sources a phone has: its
 * photo library and camera (an `<input type="file">`, as the Studio's apps
 * do), Files, the gallery, a generated picture.
 */

/** The catalog entries the image sources stand for. */
const PICTURE_ENTRIES = new Set(["image", "galleryImage", "generateImage"]);

export type ImageSource = {
  id: string;
  label: string;
  Icon: ComponentType<CentralIconBaseProps>;
  run: (editor: Editor) => void;
};

export const IMAGE_SOURCES: ImageSource[] = [
  {
    id: "library",
    label: t("Photo library"),
    Icon: IconImages2,
    run: (editor) => requestPhoto(editor, "library"),
  },
  {
    id: "camera",
    label: t("Take a photo"),
    Icon: IconCamera1,
    run: (editor) => requestPhoto(editor, "camera"),
  },
  {
    id: "files",
    label: t("Files"),
    Icon: IconFiles,
    run: (editor) => {
      void insertImageFromFile(editor);
    },
  },
  {
    id: "gallery",
    label: t("From the gallery"),
    Icon: IconImages1,
    run: (editor) => requestGalleryImage(editor),
  },
  {
    id: "generate",
    label: t("Generate an image"),
    Icon: IconImageSparkle,
    run: (editor) =>
      requestIllustration(editor, { kind: "prompt", pos: editor.state.selection.from }),
  },
];

/** Which catalog entries each source covers, for the test that holds the
 * phone to the palette. */
export const SOURCE_COVERS: Record<string, string> = {
  files: "image",
  gallery: "galleryImage",
  generate: "generateImage",
};

/** The catalog as the phone lists it: in the palette's order, the picture
 * entries folded into one that opens the sources. */
export function dockedEntries(): (BlockEntry | "image")[] {
  const out: (BlockEntry | "image")[] = [];
  for (const entry of BLOCK_ENTRIES) {
    if (!PICTURE_ENTRIES.has(entry.id)) out.push(entry);
    else if (!out.includes("image")) out.push("image");
  }
  return out;
}

/** Where a menu stands above the docked bar: on the keyboard when it is up,
 * else on the home indicator. */
export function dockedMenuBottom(keyboardInset: number, barHeight: number): string {
  return keyboardInset > 0
    ? `${keyboardInset + barHeight}px`
    : `calc(${barHeight}px + env(safe-area-inset-bottom, 0px))`;
}

type MenuProps = {
  editor: Editor;
  bottom: string;
  onDone: () => void;
};

/** Each row keeps the editor's focus (and the keyboard) on press. */
function keepFocus(event: { preventDefault: () => void }) {
  event.preventDefault();
}

export function DockedInsertMenu({
  editor,
  bottom,
  onDone,
  onImage,
}: MenuProps & {
  onImage: () => void;
}) {
  let section: BlockGroup | null = null;
  const rows = dockedEntries().flatMap((entry, index) => {
    const group: BlockGroup = entry === "image" ? "images" : entry.group;
    const heading =
      group !== section ? (
        <div key={`section-${group}`} className="note-docked-menu-section" role="presentation">
          {blockGroupLabel(group)}
        </div>
      ) : null;
    section = group;
    const item =
      entry === "image" ? (
        <button
          key="image"
          type="button"
          role="menuitem"
          aria-haspopup="menu"
          style={{ "--item-index": index } as CSSProperties}
          onPointerDown={keepFocus}
          onMouseDown={keepFocus}
          onClick={onImage}
        >
          <IconImages2 size={18} aria-hidden />
          <span>{t("Image")}</span>
        </button>
      ) : (
        <button
          key={entry.id}
          type="button"
          role="menuitem"
          style={{ "--item-index": index } as CSSProperties}
          onPointerDown={keepFocus}
          onMouseDown={keepFocus}
          onClick={() => {
            onDone();
            applyBlockEntry(entry, editor);
          }}
        >
          <entry.Icon size={18} aria-hidden />
          <span>{entry.label}</span>
        </button>
      );
    return heading ? [heading, item] : [item];
  });
  return (
    <div
      className="note-docked-menu"
      role="menu"
      aria-label={t("Insert block")}
      style={{ bottom, "--menu-bottom": bottom } as CSSProperties}
      onPointerDown={keepFocus}
      onMouseDown={keepFocus}
    >
      {rows}
    </div>
  );
}

export function DockedImageMenu({ editor, bottom, onDone }: MenuProps) {
  return (
    <div
      className="note-docked-menu"
      role="menu"
      aria-label={t("Insert an image")}
      style={{ bottom, "--menu-bottom": bottom } as CSSProperties}
      onPointerDown={keepFocus}
      onMouseDown={keepFocus}
    >
      {IMAGE_SOURCES.map((source, index) => (
        <button
          key={source.id}
          type="button"
          role="menuitem"
          data-source={source.id}
          style={{ "--item-index": index } as CSSProperties}
          onPointerDown={keepFocus}
          onMouseDown={keepFocus}
          onClick={() => {
            onDone();
            source.run(editor);
          }}
        >
          <source.Icon size={18} aria-hidden />
          <span>{source.label}</span>
        </button>
      ))}
    </div>
  );
}

/**
 * What the desktop's block handle offers for the block under the caret, on
 * the docked bar instead, since a phone has no handle: a table's rows and
 * columns, and a picture's generated replacement (ADR-0177).
 */
export function DockedBlockTools({
  editor,
  onAfterCommand,
}: {
  editor: Editor;
  onAfterCommand: () => void;
}) {
  const { selection } = editor.state;
  const picture =
    selection instanceof NodeSelection &&
    selection.node.type.name === "noteImage" &&
    selection.node.attrs.asset
      ? { pos: selection.from, node: selection.node }
      : null;
  if (inTable(editor)) {
    return (
      <>
        {TABLE_ACTIONS.map((action) => (
          <button
            key={action.id}
            type="button"
            data-tool={`table-${action.id}`}
            disabled={!canRunTableAction(editor, action)}
            onPointerDown={keepFocus}
            onMouseDown={keepFocus}
            onClick={() => {
              runTableAction(editor, action);
              onAfterCommand();
            }}
            title={action.label}
            aria-label={action.label}
          >
            <action.Icon size={16} />
          </button>
        ))}
        <span className="divider" aria-hidden />
      </>
    );
  }
  if (picture) {
    return (
      <>
        <button
          type="button"
          data-tool="replace-generated"
          onPointerDown={keepFocus}
          onMouseDown={keepFocus}
          onClick={() =>
            requestIllustration(editor, {
              kind: "replace",
              pos: picture.pos,
              prompt: String(picture.node.attrs.alt ?? ""),
              replace: String(picture.node.attrs.asset),
            })
          }
          title={t("Replace with a generated image")}
          aria-label={t("Replace with a generated image")}
        >
          <IconImageSparkle size={16} />
        </button>
        <span className="divider" aria-hidden />
      </>
    );
  }
  return null;
}
