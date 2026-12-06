import { type ReactNode, useId } from "react";
import assembleCover from "../../../assets/studio-home/assemble.webp";
import audioCover from "../../../assets/studio-home/audio.webp";
import imageCover from "../../../assets/studio-home/image.webp";
import videoCover from "../../../assets/studio-home/video.webp";
import { t } from "../../../lib/i18n";
import type { MediaCatalog } from "../../../lib/studio/types";
import type { StudioPlace } from "../studio-place";
import { HomeMosaic } from "./HomeMosaic";
import { HomeRequest } from "./HomeRequest";
import "./home.css";

type Tile = { label: string; description: string; cover: string; to: StudioPlace };

/**
 * The Studio's home (ADR-0170): "What are we making?". A request box that
 * makes a first picture in two gestures and files it in a project, the four
 * desks as tiles, the shortcuts to the tools, and every template and recipe
 * to start from.
 */
export function StudioHome({
  onOpen,
  catalog,
  catalogLoading,
  catalogError,
  onRetryCatalog,
  onWorking,
}: {
  onOpen: (place: StudioPlace) => void;
  catalog: MediaCatalog | undefined;
  catalogLoading: boolean;
  catalogError?: string;
  onRetryCatalog: () => void;
  onWorking?: (count: number) => void;
}) {
  const tiles: Tile[] = [
    {
      label: t("Image"),
      description: t("Draw from a prompt, then retouch it, upscale it or use it in a composition."),
      cover: imageCover,
      // The tile starts the desk afresh; the bar's media switch keeps the tool.
      to: { place: "desk", desk: "image", tool: "create" },
    },
    {
      label: t("Video"),
      description: t("Animate a picture or write a shot."),
      cover: videoCover,
      to: { place: "desk", desk: "video" },
    },
    {
      label: t("Audio"),
      description: t("A voice, a sound effect or a piece of music."),
      cover: audioCover,
      to: { place: "desk", desk: "audio" },
    },
    {
      label: t("Assemble"),
      description: t("Put clips in order and export the cut."),
      cover: assembleCover,
      to: { place: "projects", section: "assemble" },
    },
  ];
  const shortcuts: Array<{ label: string; to: StudioPlace }> = [
    { label: t("Retouch"), to: { place: "desk", desk: "image", tool: "retouch" } },
    { label: t("Compose"), to: { place: "desk", desk: "image", tool: "compose" } },
    { label: t("Film projects"), to: { place: "projects", section: "films" } },
    { label: t("Bible"), to: { place: "projects", section: "bible" } },
  ];
  // A tile is named by its label; its line says what it does, once.
  const describedBy = useId();
  return (
    <div className="studio-home">
      <header className="studio-home-header">
        <h1>{t("What are we making?")}</h1>
        <p>{t("Write it and generate: the picture lands in a project and in the gallery.")}</p>
      </header>
      <HomeRequest
        catalog={catalog}
        catalogLoading={catalogLoading}
        catalogError={catalogError}
        onRetryCatalog={onRetryCatalog}
        onOpen={onOpen}
        onWorking={onWorking}
      />
      <ul className="studio-home-tiles">
        {tiles.map((tile, index) => (
          <li key={tile.label}>
            <button
              type="button"
              className="studio-home-tile"
              aria-label={tile.label}
              aria-describedby={`${describedBy}-${index}`}
              onClick={() => onOpen(tile.to)}
            >
              <TileCover src={tile.cover} />
              <span className="studio-home-tile-label">{tile.label}</span>
              <span id={`${describedBy}-${index}`} className="studio-home-tile-description">
                {tile.description}
              </span>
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
      <HomeMosaic />
    </div>
  );
}

function TileCover({ src }: { src: string }): ReactNode {
  return (
    <span className="studio-home-tile-cover">
      <img src={src} alt="" decoding="async" />
    </span>
  );
}
