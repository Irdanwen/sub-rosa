/**
 * What can be done to a table, and only that.
 *
 * Rows and columns come and go. A header row is not a switch: markdown has no
 * headerless table, so the file's first row is always its header and a
 * "header off" control would be undone by the next blur
 * (`spec/note-controls-must-serialize.md`). Merging cells is off for the same
 * reason: a pipe table has no merged cell.
 */

import type { ChainedCommands, Editor } from "@tiptap/react";
import type { CentralIconBaseProps } from "central-icons/CentralIconBase";
import { IconColumnWideAdd } from "central-icons/IconColumnWideAdd";
import { IconColumnWideRemove } from "central-icons/IconColumnWideRemove";
import { IconSquareMinus } from "central-icons/IconSquareMinus";
import { IconSquarePlus } from "central-icons/IconSquarePlus";
import { IconTrashCan } from "central-icons/IconTrashCan";
import type { ComponentType } from "react";
import { t } from "../../lib/i18n";

export type TableAction = {
  id: string;
  label: string;
  Icon: ComponentType<CentralIconBaseProps>;
  apply: (chain: ChainedCommands) => ChainedCommands;
};

export const TABLE_ACTIONS: TableAction[] = [
  {
    id: "addRowAfter",
    label: t("Add a row below"),
    Icon: IconSquarePlus,
    apply: (chain) => chain.addRowAfter(),
  },
  {
    id: "addColumnAfter",
    label: t("Add a column to the right"),
    Icon: IconColumnWideAdd,
    apply: (chain) => chain.addColumnAfter(),
  },
  {
    id: "deleteRow",
    label: t("Delete this row"),
    Icon: IconSquareMinus,
    apply: (chain) => chain.deleteRow(),
  },
  {
    id: "deleteColumn",
    label: t("Delete this column"),
    Icon: IconColumnWideRemove,
    apply: (chain) => chain.deleteColumn(),
  },
  {
    id: "deleteTable",
    label: t("Delete the table"),
    Icon: IconTrashCan,
    apply: (chain) => chain.deleteTable(),
  },
];

/** True when the caret is in a table cell. */
export function inTable(editor: Editor) {
  return editor.isActive("table");
}

/** Run a table action from the caret. */
export function runTableAction(editor: Editor, action: TableAction) {
  action.apply(editor.chain().focus()).run();
}

/** Whether the action can run from the caret now. */
export function canRunTableAction(editor: Editor, action: TableAction) {
  return action.apply(editor.can().chain()).run();
}
