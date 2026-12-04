import { IconAudio } from "central-icons/IconAudio";
import { IconImages1 } from "central-icons/IconImages1";
import { IconScissors1 } from "central-icons/IconScissors1";
import { IconVideo } from "central-icons/IconVideo";
import type { ReactNode } from "react";
import { t } from "../../lib/i18n";
import type { StudioPlace } from "./studio-place";

type Tile = { label: string; description: string; icon: ReactNode; to: StudioPlace };

/**
 * The Studio's home (ADR-0170): where it opens, and the way to every desk and
 * tool until the project's creation panel takes them over. The request box and
 * the template mosaic come in their own change; this is the floor that keeps
 * every screen the six tabs reached one or two clicks away.
 */
export function StudioHome({ onOpen }: { onOpen: (place: StudioPlace) => void }) {
  const tiles: Tile[] = [
    {
      label: t("Image"),
      description: t("Draw from a prompt, then retouch, compose or enlarge it."),
      icon: <IconImages1 size={22} aria-hidden />,
      to: { place: "desk", desk: "image" },
    },
    {
      label: t("Video"),
      description: t("Animate a picture or write a shot."),
      icon: <IconVideo size={22} aria-hidden />,
      to: { place: "desk", desk: "video" },
    },
    {
      label: t("Audio"),
      description: t("A voice, a sound effect or a piece of music."),
      icon: <IconAudio size={22} aria-hidden />,
      to: { place: "desk", desk: "audio" },
    },
    {
      label: t("Timeline"),
      description: t("Put clips in order and export the cut."),
      icon: <IconScissors1 size={22} aria-hidden />,
      to: { place: "projects", section: "assemble" },
    },
  ];
  const shortcuts: Array<{ label: string; to: StudioPlace }> = [
    { label: t("Retouch"), to: { place: "desk", desk: "image", tool: "retouch" } },
    { label: t("Compose"), to: { place: "desk", desk: "image", tool: "compose" } },
    { label: t("Film projects"), to: { place: "projects", section: "films" } },
    { label: t("Bible"), to: { place: "projects", section: "bible" } },
  ];
  return (
    <div className="studio-home">
      <header className="studio-home-header">
        <h1>{t("What are we making?")}</h1>
        <p>{t("Everything you make lands in the gallery.")}</p>
      </header>
      <ul className="studio-home-tiles">
        {tiles.map((tile) => (
          <li key={tile.label}>
            <button type="button" className="studio-home-tile" onClick={() => onOpen(tile.to)}>
              <span className="studio-home-tile-icon">{tile.icon}</span>
              <span className="studio-home-tile-label">{tile.label}</span>
              <span className="studio-home-tile-description">{tile.description}</span>
            </button>
          </li>
        ))}
      </ul>
      <nav className="studio-home-shortcuts" aria-label={t("Go straight to")}>
        <span className="studio-home-shortcuts-label">{t("Go straight to")}</span>
        {shortcuts.map((shortcut) => (
          <button
            key={shortcut.label}
            type="button"
            className="studio-home-shortcut"
            onClick={() => onOpen(shortcut.to)}
          >
            {shortcut.label}
          </button>
        ))}
      </nav>
    </div>
  );
}
