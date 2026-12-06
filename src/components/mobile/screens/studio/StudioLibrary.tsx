import { t } from "../../../../lib/i18n";
import { IconPlay } from "central-icons-filled/IconPlay";
import { IconCheckmark1Small } from "central-icons/IconCheckmark1Small";
import { useState } from "react";
import { usePlayableMediaUrl, useArtifactThumbnail } from "../../../../lib/artifact-media";
import type { ArtifactKind, StudioArtifact } from "../../../../lib/studio/types";
import { Spinner } from "../../../ui/Spinner";
import { formatNoteTime } from "../NoteRow";
import { markMediaPlayback } from "./StudioControls";

/** What each gallery bucket is called, in the one place both the picker and
 * the tiles read it from. */
function _kindLabel(kind: ArtifactKind): string {
  const labels: Record<ArtifactKind, string> = {
    image: t("Images"),
    video: t("Videos"),
    music: t("Music"),
    speech: t("Speech"),
    sfx: t("Effects"),
  };
  return labels[kind];
}

export { dayLabel } from "../../../../lib/studio/gallery-view";

/**
 * The last few things of a kind, under a project's form: its media, in short.
 *
 * Under a form, what helps is what you just made; the rest is one tap away in
 * the project's media. A render that lands rises into place once.
 */
export function RecentStrip({
  items,
  kind,
  onOpen,
  onSeeAll,
  pending = [],
  title,
  arrived,
}: {
  items: StudioArtifact[];
  kind: ArtifactKind;
  onOpen: (artifact: StudioArtifact) => void;
  /** Opens the whole of it; without it the strip offers no way there. */
  onSeeAll?: () => void;
  /** Renders not here yet, shown first in the place they will take. Never
   * artifacts: nothing is written to the gallery before it exists. */
  pending?: { key: string }[];
  /** What the strip is called; "Recent" when it says nothing. */
  title?: string;
  /** Files that just landed (lib/studio/arrival.ts). */
  arrived?: ReadonlySet<string>;
}) {
  if (items.length === 0 && pending.length === 0) return null;
  const heading = title ?? t("Recent");
  const isAudioKind = kind === "music" || kind === "speech" || kind === "sfx";
  const recent = items.slice(0, isAudioKind ? 3 : 12);
  return (
    <section className="mobile-studio-recent" aria-label={heading}>
      <div className="mobile-studio-recent-head">
        <h2 className="mobile-studio-recent-title">{heading}</h2>
        {onSeeAll ? (
          <button type="button" className="mobile-chip-button" onClick={onSeeAll}>
            {t("See all")}
          </button>
        ) : null}
      </div>
      {isAudioKind ? (
        <ul className="mobile-note-list" aria-label={t("Generated audio")}>
          {pending.map((entry) => (
            <li key={entry.key} className="mobile-music-row mobile-music-row-pending stage-pending">
              <span className="mobile-studio-pending-label">{t("Rendering")}</span>
            </li>
          ))}
          {recent.map((artifact) => (
            <MusicRow
              key={artifact.path}
              artifact={artifact}
              selecting={false}
              selected={false}
              onToggle={() => undefined}
              arrived={arrived?.has(artifact.id)}
            />
          ))}
        </ul>
      ) : (
        <div className="mobile-studio-recent-strip">
          {pending.map((entry) => (
            <span
              key={entry.key}
              className="mobile-studio-cell mobile-studio-cell-pending stage-pending"
            >
              <span className="mobile-studio-pending-label">{t("Rendering")}</span>
            </span>
          ))}
          {recent.map((artifact) => (
            <GalleryCell
              key={artifact.path}
              artifact={artifact}
              onOpen={() => onOpen(artifact)}
              arrived={arrived?.has(artifact.id)}
            />
          ))}
        </div>
      )}
    </section>
  );
}

/**
 * A library tile: the picture, plus what made it.
 *
 * The per-kind strips are three columns of bare thumbnails, which is right for
 * glancing at what you just generated. The library is where you go to *find*
 * something, so it trades a column for a caption: without one, a grid of
 * images carries no prompt, no model, and no way to tell a video from a still.
 */
export function LibraryCell({
  artifact,
  onOpen,
  selecting = false,
  selected = false,
}: {
  artifact: StudioArtifact;
  onOpen: () => void;
  selecting?: boolean;
  selected?: boolean;
}) {
  const thumbnail = useArtifactThumbnail(artifact);
  // Only a clip that failed to decode reaches a media element, and that is the
  // one case where its own metadata is the only place a length can come from.
  const [measured, setMeasured] = useState<number | null>(null);
  const isVideo = artifact.kind === "video";
  const seconds = thumbnail?.durationSeconds ?? measured;
  const duration = seconds && seconds > 0 ? formatClipLength(seconds) : "";

  return (
    <div className="mobile-library-item">
      <button
        type="button"
        className="mobile-studio-cell"
        data-selected={selected ? "true" : undefined}
        onClick={onOpen}
      >
        {thumbnail ? (
          thumbnail.kind === "media" ? (
            // A clip whose poster could not be read. `#t=0.1` asks WKWebView to
            // paint the first frame; it often refuses, and the tile then shows
            // its own background rather than nothing at all.
            <video
              src={`${thumbnail.src}#t=0.1`}
              muted
              playsInline
              preload="metadata"
              onLoadedMetadata={(event) => {
                const length = event.currentTarget.duration;
                if (Number.isFinite(length) && length > 0) setMeasured(length);
              }}
            />
          ) : (
            <img src={thumbnail.src} alt={artifact.prompt || t("Generated image")} />
          )
        ) : (
          <span className="mobile-studio-cell-loading" aria-hidden />
        )}
        {isVideo ? (
          <span className="mobile-library-badge" aria-hidden>
            <IconPlay size={11} />
            {duration}
          </span>
        ) : null}
        {selecting ? (
          <span
            className="mobile-studio-cell-check"
            data-on={selected ? "true" : undefined}
            aria-hidden
          >
            {selected ? <IconCheckmark1Small size={14} /> : null}
          </span>
        ) : null}
      </button>
      <span className="mobile-library-caption">
        <span className="mobile-library-prompt">
          {artifact.prompt?.trim() || t("No prompt recorded")}
        </span>
        <span className="mobile-library-meta">
          {[artifact.model, formatNoteTime(new Date(artifact.createdAt).toISOString())]
            .filter(Boolean)
            .join(" · ")}
        </span>
      </span>
    </div>
  );
}

/** "0:42", "3:07" — the way a player writes it. */
export function formatClipLength(seconds: number): string {
  const whole = Math.round(seconds);
  const minutes = Math.floor(whole / 60);
  return `${minutes}:${(whole % 60).toString().padStart(2, "0")}`;
}

export function GalleryCell({
  artifact,
  onOpen,
  selecting = false,
  selected = false,
  arrived = false,
}: {
  artifact: StudioArtifact;
  onOpen: () => void;
  selecting?: boolean;
  selected?: boolean;
  arrived?: boolean;
}) {
  const thumbnail = useArtifactThumbnail(artifact);
  return (
    <button
      type="button"
      className="mobile-studio-cell"
      data-selected={selected ? "true" : undefined}
      data-arrived={arrived ? "true" : undefined}
      onClick={onOpen}
    >
      {thumbnail ? (
        thumbnail.kind === "media" ? (
          // Only a clip that decoded no picture lands here; see `LibraryCell`.
          <video src={`${thumbnail.src}#t=0.1`} muted playsInline preload="metadata" />
        ) : (
          <img src={thumbnail.src} alt={artifact.prompt ?? t("Generated image")} />
        )
      ) : (
        <span className="mobile-studio-cell-loading" aria-hidden />
      )}
      {selecting ? (
        <span
          className="mobile-studio-cell-check"
          data-on={selected ? "true" : undefined}
          aria-hidden
        >
          {selected ? <IconCheckmark1Small size={14} /> : null}
        </span>
      ) : null}
    </button>
  );
}

export function MusicRow({
  artifact,
  selecting,
  selected,
  onToggle,
  arrived = false,
}: {
  artifact: StudioArtifact;
  selecting: boolean;
  selected: boolean;
  onToggle: () => void;
  arrived?: boolean;
}) {
  const { src, onError } = usePlayableMediaUrl(artifact);
  return (
    <li
      className="mobile-music-row"
      data-selected={selected ? "true" : undefined}
      data-arrived={arrived ? "true" : undefined}
    >
      {selecting ? (
        <button
          type="button"
          className="mobile-studio-row-check"
          data-on={selected ? "true" : undefined}
          onClick={onToggle}
          aria-label={selected ? t("Deselect track") : t("Select track")}
        >
          {selected ? <IconCheckmark1Small size={14} /> : null}
        </button>
      ) : null}
      <span className="mobile-note-row-title">{artifact.prompt?.slice(0, 60) || t("Track")}</span>
      {src ? (
        <audio
          src={src}
          controls
          preload="metadata"
          onError={onError}
          onPlay={() => markMediaPlayback(true)}
          onPause={() => markMediaPlayback(false)}
          onEnded={() => markMediaPlayback(false)}
        />
      ) : (
        <Spinner />
      )}
    </li>
  );
}
