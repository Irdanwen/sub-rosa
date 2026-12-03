import "../../styles/code-space.css";
import { IconBubble3 } from "central-icons/IconBubble3";
import { IconCode } from "central-icons/IconCode";
import { useEffect, useRef, useState } from "react";
import {
  lastSpaceVia,
  SPACES,
  type Space,
  setSpace,
  spaceOfKey,
  spaceShortcutLabel,
  useSpace,
} from "../../lib/code/space";
import { t } from "../../lib/i18n";
import { openModalCount } from "../../lib/modal-focus";

function spaceLabel(space: Space) {
  return space === "chat" ? t("Chat") : t("Code");
}

/**
 * ⌥⌘← and ⌥⌘→ choose the space, with the focus anywhere, the message box
 * included: the chord is not one a field uses. Mounted once, by the sidebar.
 * It is off where the switch is not on screen (Settings), under a modal
 * surface (the page behind it is not the person's to change) and while an
 * input method is composing (the arrows then move inside the composition).
 */
export function useSpaceShortcut(enabled = true) {
  useEffect(() => {
    if (!enabled) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || openModalCount() > 0) return;
      const space = spaceOfKey(event);
      if (!space) return;
      event.preventDefault();
      setSpace(space, "keyboard");
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [enabled]);
}

/** The space said aloud, as a person who cannot see the switch needs it. */
function spaceAnnouncement(space: Space) {
  return space === "chat" ? t("Chat space") : t("Code space");
}

/**
 * Says the space once it changes, by pointer or by key, and says nothing at
 * mount: the person did not change anything then. A polite status, so it
 * waits for what the screen reader is saying.
 */
function SpaceAnnouncer({ space }: { space: Space }) {
  // Compared with the space last seen, not with "is this the first run":
  // a development build runs every effect twice at mount, and that must say
  // nothing either.
  const seen = useRef(space);
  const [said, setSaid] = useState("");
  useEffect(() => {
    if (seen.current === space) return;
    seen.current = space;
    setSaid(spaceAnnouncement(space));
  }, [space]);
  return (
    <span role="status" aria-live="polite" className="space-switch-announcement">
      {said}
    </span>
  );
}

/**
 * The Chat | Code switch at the top of the sidebar: two buttons, the one
 * pressed announced as such, and an indicator that slides under it.
 */
export function SpaceSwitch() {
  const space = useSpace();
  return (
    <fieldset
      className="space-switch"
      aria-label={t("Space")}
      data-space={space}
      data-via={lastSpaceVia()}
    >
      <span className="space-switch-indicator" aria-hidden="true" />
      <SpaceAnnouncer space={space} />
      {SPACES.map((option) => (
        <button
          key={option}
          type="button"
          className="space-switch-option"
          aria-pressed={space === option}
          title={t("{space} space, {shortcut}", {
            space: spaceLabel(option),
            shortcut: spaceShortcutLabel(option),
          })}
          onClick={() => setSpace(option, "pointer")}
        >
          {option === "chat" ? (
            <IconBubble3 size={14} aria-hidden />
          ) : (
            <IconCode size={14} aria-hidden />
          )}
          <span>{spaceLabel(option)}</span>
        </button>
      ))}
    </fieldset>
  );
}
