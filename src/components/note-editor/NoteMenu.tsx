import type { CentralIconBaseProps } from "central-icons/CentralIconBase";
import type { ComponentType, KeyboardEvent, RefObject } from "react";
import { Popover } from "../ui/Popover";

export type NoteMenuEntry =
  | {
      kind?: "item";
      id: string;
      label: string;
      Icon?: ComponentType<CentralIconBaseProps>;
      /** Marks what the block already is. */
      active?: boolean;
      disabled?: boolean;
      danger?: boolean;
      run: () => void;
    }
  | { kind: "heading"; id: string; label: string }
  | { kind: "separator"; id: string };

/**
 * A short menu of the editor's (the block handle's, the formatting bar's),
 * in the app's anchored popover. Focus, Tab, Escape and the press outside
 * come from `Popover`, so `useModalFocus` holds them (spec/modal-focus.md);
 * this adds only the arrow keys a menu is walked with.
 */
export function NoteMenu({
  anchorRef,
  open,
  onClose,
  label,
  entries,
}: {
  anchorRef: RefObject<HTMLElement | null>;
  open: boolean;
  onClose: () => void;
  label: string;
  entries: NoteMenuEntry[];
}) {
  const walk = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const items = Array.from(
      event.currentTarget.querySelectorAll<HTMLButtonElement>(
        "button[role=menuitem]:not(:disabled)",
      ),
    );
    if (!items.length) return;
    event.preventDefault();
    const index = items.indexOf(document.activeElement as HTMLButtonElement);
    const step = event.key === "ArrowDown" ? 1 : -1;
    items[(index + step + items.length) % items.length]?.focus();
  };

  return (
    <Popover
      anchorRef={anchorRef}
      open={open}
      onClose={onClose}
      label={label}
      role="menu"
      width={248}
      className="note-menu"
    >
      {/* biome-ignore lint/a11y/noStaticElementInteractions: arrow keys walk the items inside */}
      <div className="note-menu-list" onKeyDown={walk}>
        {entries.map((entry) => {
          if (entry.kind === "heading") {
            return (
              <div key={entry.id} className="note-menu-heading" role="presentation">
                {entry.label}
              </div>
            );
          }
          if (entry.kind === "separator") {
            return <hr key={entry.id} className="note-menu-separator" />;
          }
          return (
            <button
              key={entry.id}
              type="button"
              role="menuitem"
              className="note-menu-item"
              data-active={entry.active || undefined}
              data-danger={entry.danger || undefined}
              disabled={entry.disabled}
              onClick={() => {
                onClose();
                // After the menu has handed focus back to its button, so the
                // editor's own focus (most actions take it) is the last word.
                window.setTimeout(entry.run, 0);
              }}
            >
              {entry.Icon ? <entry.Icon size={16} aria-hidden="true" /> : <span />}
              <span>{entry.label}</span>
            </button>
          );
        })}
      </div>
    </Popover>
  );
}
