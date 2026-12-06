import { IconCrossMedium } from "central-icons/IconCrossMedium";
import { useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { t } from "../../lib/i18n";
import { useModalFocus } from "../../lib/modal-focus";
import { noteAssetUrl } from "../../lib/note-assets";
import "../studio/media-viewer.css";

/**
 * A picture of a note, looked at properly: full window, never cropped, with
 * the same ground, keys and way out as the Studio's media viewer, whose
 * stylesheet it wears. It is its own component because that viewer walks a
 * list of generated files with their model and prompt, and a picture of a
 * note has neither: it has a caption.
 */
export function NoteImageViewer({
  asset,
  caption,
  onClose,
}: {
  asset: string;
  caption: string;
  onClose: () => void;
}) {
  const surface = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const [actualSize, setActualSize] = useState(false);
  // Escape, the Tab trap and focus back where it was: spec/modal-focus.md.
  useModalFocus(surface, { onClose, lockScroll: true });
  const title = caption || t("Image");

  return createPortal(
    <div
      ref={surface}
      className="media-viewer note-image-viewer"
      role="dialog"
      aria-modal="true"
      aria-labelledby={titleId}
      tabIndex={-1}
    >
      <header className="media-viewer-bar">
        <div className="media-viewer-heading">
          <h2 id={titleId}>{title}</h2>
        </div>
        <button
          type="button"
          className="media-viewer-icon"
          aria-label={t("Close")}
          title={t("Close")}
          onClick={onClose}
        >
          <IconCrossMedium size={16} />
        </button>
      </header>
      {/* biome-ignore lint/a11y/noStaticElementInteractions: a press on the backdrop closes, as Escape does from the keyboard */}
      <div
        className="media-viewer-stage"
        data-actual-size={actualSize}
        onMouseDown={(event) => {
          if (event.target === event.currentTarget) onClose();
        }}
      >
        <button
          type="button"
          className="media-viewer-zoom"
          aria-pressed={actualSize}
          aria-label={actualSize ? t("Fit to the window") : t("Show at actual size")}
          onClick={(event) => {
            // The button spans the stage so the picture can be fitted to it; a
            // pointer click beside the picture is a click on the backdrop.
            if (event.detail !== 0 && event.target === event.currentTarget && !actualSize)
              onClose();
            else setActualSize((value) => !value);
          }}
        >
          <img src={noteAssetUrl(asset)} alt={caption} />
        </button>
      </div>
    </div>,
    document.body,
  );
}
