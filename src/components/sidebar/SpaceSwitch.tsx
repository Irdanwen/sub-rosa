import "../../styles/code-space.css";
import { IconBubble3 } from "central-icons/IconBubble3";
import { IconCode } from "central-icons/IconCode";
import { useEffect } from "react";
import {
  SPACES,
  type Space,
  setSpace,
  spaceOfKey,
  spaceShortcutLabel,
  useSpace,
} from "../../lib/code/space";
import { t } from "../../lib/i18n";

function spaceLabel(space: Space) {
  return space === "chat" ? t("Chat") : t("Code");
}

/**
 * ⌥⌘← and ⌥⌘→ choose the space, with the focus anywhere, the message box
 * included: the chord is not one a field uses. Mounted once, by the sidebar.
 */
export function useSpaceShortcut() {
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const space = spaceOfKey(event);
      if (!space) return;
      event.preventDefault();
      setSpace(space, "keyboard");
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);
}

/**
 * The Chat | Code switch at the top of the sidebar: two buttons, the one
 * pressed announced as such, and an indicator that slides under it.
 */
export function SpaceSwitch() {
  const space = useSpace();
  return (
    <fieldset className="space-switch" aria-label={t("Space")} data-space={space}>
      <span className="space-switch-indicator" aria-hidden="true" />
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
