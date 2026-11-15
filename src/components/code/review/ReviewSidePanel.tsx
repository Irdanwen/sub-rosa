import { IconCrossMedium } from "central-icons/IconCrossMedium";
import { type ReactNode, type RefObject, useEffect, useId } from "react";
import { createPortal } from "react-dom";
import { codeSurfaceRoot } from "../../../lib/code/dock";
import { t } from "../../../lib/i18n";

/**
 * The review's place: the right side panel, beside the chat (audit P2,
 * plan's three panes), not a dialog over it. The conversation stays
 * readable and the composer stays usable: while the panel is out,
 * `body[data-code-review="open"]` hands it the right of the window as the
 * files panel does (`code-review.css`), with no line added to the
 * workspace. It is not modal (spec/modal-focus.md, exceptions): Tab leaves
 * it, and the review's keys act only while the focus is inside it.
 */
export function ReviewSidePanel({
  panelRef,
  title,
  description,
  footer,
  onClose,
  children,
}: {
  panelRef: RefObject<HTMLElement>;
  title: ReactNode;
  description?: ReactNode;
  footer?: ReactNode;
  onClose: () => void;
  children: ReactNode;
}) {
  const titleId = useId();
  const descriptionId = useId();
  useEffect(() => {
    const back = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    document.body.dataset.codeReview = "open";
    // The review's keys work at once, as they did in the dialog.
    panelRef.current?.focus({ preventScroll: true });
    return () => {
      delete document.body.dataset.codeReview;
      if (back?.isConnected) back.focus({ preventScroll: true });
    };
  }, [panelRef]);
  return createPortal(
    <aside
      ref={panelRef}
      tabIndex={-1}
      className="agent-artifact-panel code-review-side"
      data-entered="true"
      aria-labelledby={titleId}
      aria-describedby={description ? descriptionId : undefined}
      onKeyDown={(event) => {
        if (event.key !== "Escape" || event.defaultPrevented) return;
        event.preventDefault();
        onClose();
      }}
    >
      <header className="agent-artifact-panel-bar code-review-side-bar">
        <h2 id={titleId} className="agent-artifact-panel-title">
          {title}
        </h2>
        <button
          type="button"
          className="dialog-close"
          aria-label={t("Close the review")}
          onClick={onClose}
        >
          <IconCrossMedium size={14} aria-hidden />
        </button>
      </header>
      {description ? (
        <p id={descriptionId} className="code-review-side-description">
          {description}
        </p>
      ) : null}
      <div className="code-review-side-body">{children}</div>
      {footer ? <footer className="code-review-side-footer">{footer}</footer> : null}
    </aside>,
    codeSurfaceRoot(),
  );
}
