import { useEffect, useMemo, useState } from "react";
import type { StudioNav } from "../../../app/mobile/nav";
import assembleCover from "../../../assets/studio-home/assemble.webp";
import audioCover from "../../../assets/studio-home/audio.webp";
import imageCover from "../../../assets/studio-home/image.webp";
import videoCover from "../../../assets/studio-home/video.webp";
import { useCarpeDiemCredits } from "../../../lib/carpe-diem-credits";
import { requestAddCredits } from "../../../lib/credits-events";
import { usePayPolicy } from "../../../lib/credits-purchase";
import { t } from "../../../lib/i18n";
import { formatCredits } from "../../../lib/studio/catalog";
import {
  dismissStandaloneImageFailure,
  readStandaloneImageFailures,
  STUDIO_IMAGE_FAILED_EVENT,
} from "../../../lib/studio/image-job-recovery";
import { rateBadge, rateSentence } from "../../../lib/studio/rate";
import { templateWorkflows } from "../../../lib/studio/workflow/templates";
import { homeEntries } from "../../studio/home/home-entries";
import { readLastProject } from "../../studio/home/home-request";
import { HomeMosaic } from "../../studio/home/HomeMosaic";
import { HomeRequest } from "../../studio/home/HomeRequest";
import { StudioRose } from "../../studio/home/StudioRose";
import { useMediaCatalog } from "../../studio/useMediaCatalog";
import { ActionSheet } from "../ActionSheet";
import { StackHeader } from "../StackHeader";
import { phoneHomeEntries, routeOfEntry, routeOfPlace } from "./studio/places";
import "../../studio/home/home.css";
import "../../studio/stage/stage.css";
import "./studio/studio-places.css";

type Mode = "image" | "video" | "audio";

/**
 * The Studio's home on the phone (ADR-0170), the root of its tab: "What are
 * we making?", the request box that makes a first picture in two gestures and
 * files it in a project, the places, the three kinds of media as tiles, the
 * tools that start from a picture, and every template and recipe a phone can
 * start. The Dock and the Scene stay (ADR-0111): the box is the desktop's
 * own, and a project's screen draws the panels on the stage.
 */
export function StudioScreen({ nav }: { nav: StudioNav }) {
  const [imageFailures, setImageFailures] = useState(readStandaloneImageFailures);
  useEffect(() => {
    const refresh = () => setImageFailures(readStandaloneImageFailures());
    window.addEventListener(STUDIO_IMAGE_FAILED_EVENT, refresh);
    return () => window.removeEventListener(STUDIO_IMAGE_FAILED_EVENT, refresh);
  }, []);
  const credits = useCarpeDiemCredits();
  const payLinkAllowed = usePayPolicy()?.linkAllowed === true;
  const [rateOpen, setRateOpen] = useState(false);
  const { catalog, error: catalogError, loading, retry } = useMediaCatalog();
  const entries = useMemo(
    () => phoneHomeEntries(homeEntries(), templateWorkflows(), catalog),
    [catalog],
  );

  const tiles: Array<{ mode: Mode; label: string; description: string; cover: string }> = [
    {
      mode: "image",
      label: t("Image"),
      description: t("Draw from a prompt, then retouch it, upscale it or use it in a composition."),
      cover: imageCover,
    },
    {
      mode: "video",
      label: t("Video"),
      description: t("Animate a picture or write a shot."),
      cover: videoCover,
    },
    {
      mode: "audio",
      label: t("Audio"),
      description: t("A voice, a sound effect or a piece of music."),
      cover: audioCover,
    },
  ];
  const places = [
    { label: t("Projects"), route: { view: "studio-projects" } as const },
    { label: t("Apps"), route: { view: "studio-apps" } as const },
    { label: t("Gallery"), route: { view: "studio-gallery" } as const },
  ];
  const shortcuts = [
    { label: t("Retouch"), route: { view: "studio-pick", tool: "retouch" } as const },
    { label: t("Compose"), route: { view: "studio-pick", tool: "compose" } as const },
    { label: t("Try it on"), route: { view: "studio-tryon" } as const },
  ];

  return (
    // The Studio is a dark room in either theme (ADR-0170): the scope gives
    // the shared furniture the room's tokens, the stage its glass.
    <div className="mobile-screen-root mobile-studio-stage stage studio-scope">
      <StackHeader
        title={t("Studio")}
        trailing={
          credits ? (
            // Said as a discount it reads without a manual, and the tap says
            // the rest.
            <button
              type="button"
              className="mobile-credits-pill"
              aria-label={t("Available credits: {credits}", {
                credits: formatCredits(credits.availableCredits),
              })}
              aria-haspopup="dialog"
              onClick={() => setRateOpen(true)}
            >
              {formatCredits(credits.availableCredits)}
              {rateBadge(credits.priceMultiplier) ? ` · ${rateBadge(credits.priceMultiplier)}` : ""}
            </button>
          ) : undefined
        }
      />
      {imageFailures[0] ? (
        <div className="stage-notice mobile-studio-notice" data-tone="error" role="alert">
          <span>
            {t("An image could not be generated: {reason}", { reason: imageFailures[0].message })}
          </span>
          <button
            type="button"
            className="mobile-chip-button"
            onClick={() => dismissStandaloneImageFailure(imageFailures[0].id)}
          >
            {t("Dismiss")}
          </button>
        </div>
      ) : null}
      <div className="mobile-settings-scroll studio-home mobile-studio-home">
        <header className="studio-home-header">
          <StudioRose />
          <h1>{t("What are we making?")}</h1>
          <p>{t("Write it and generate: the picture lands in a project and in the gallery.")}</p>
        </header>
        <nav className="mobile-studio-places" aria-label={t("Studio")}>
          {places.map((place) => (
            <button
              key={place.route.view}
              type="button"
              className="mobile-studio-place"
              onClick={() => nav.push(place.route)}
            >
              {place.label}
            </button>
          ))}
        </nav>
        <HomeRequest
          catalog={catalog}
          catalogLoading={loading}
          catalogError={catalogError}
          onRetryCatalog={retry}
          onOpen={(place) => {
            const route = routeOfPlace(place);
            if (route) nav.push(route);
          }}
        />
        <ul className="studio-home-tiles mobile-studio-tiles">
          {tiles.map((tile) => (
            <li key={tile.mode}>
              <button
                type="button"
                className="studio-home-tile"
                aria-label={tile.label}
                aria-describedby={`mobile-studio-tile-${tile.mode}`}
                onClick={() =>
                  // A tile opens the last project in its mode, or an untitled
                  // one its first render makes.
                  nav.push({
                    view: "studio-project",
                    mode: tile.mode,
                    projectId: readLastProject() ?? undefined,
                  })
                }
              >
                <span className="studio-home-tile-cover">
                  <img src={tile.cover} alt="" decoding="async" />
                </span>
                <span className="studio-home-tile-label">{tile.label}</span>
                <span
                  id={`mobile-studio-tile-${tile.mode}`}
                  className="studio-home-tile-description"
                >
                  {tile.description}
                </span>
              </button>
            </li>
          ))}
          {/* The timeline is the computer's: said here, in its place, rather
              than drawn as a tile that would open nothing. */}
          <li>
            <div className="studio-home-tile mobile-studio-tile-elsewhere">
              <span className="studio-home-tile-cover">
                <img src={assembleCover} alt="" decoding="async" />
              </span>
              <span className="studio-home-tile-label">{t("Timeline")}</span>
              <span className="studio-home-tile-description">
                {t("On the computer: a project's clips, sound and titles are cut there.")}
              </span>
            </div>
          </li>
        </ul>
        <nav className="studio-home-shortcuts" aria-label={t("Go straight to")}>
          <span className="studio-home-shortcuts-label">{t("Go straight to")}</span>
          {shortcuts.map((shortcut) => (
            <button
              key={shortcut.label}
              type="button"
              className="studio-home-shortcut"
              onClick={() => nav.push(shortcut.route)}
            >
              {shortcut.label}
            </button>
          ))}
        </nav>
        <HomeMosaic entries={entries} onOpenEntry={(entry) => nav.push(routeOfEntry(entry))} />
      </div>
      {rateOpen && credits ? (
        <ActionSheet
          title={formatCredits(credits.availableCredits)}
          subtitle={rateSentence(credits.priceMultiplier)}
          actions={payLinkAllowed ? [{ label: t("Top up"), onAction: requestAddCredits }] : []}
          closeLabel={t("OK")}
          onClose={() => setRateOpen(false)}
        />
      ) : null}
    </div>
  );
}
