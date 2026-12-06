/**
 * The page view: the note on the paper the PDF export prints it on
 * (ADR-0176), A4 or Letter on a desk, with its margins, the title at the top
 * of the first page, the running header from the second, "page / pages" at
 * each foot, and every break the file will have, written or computed. The
 * note stays editable; nothing here enters the markdown.
 *
 * The tree is the same whether the view is on or off, so turning it on never
 * remounts the editor under the caret: only the chrome around the editor
 * comes and goes.
 *
 * Measuring is a loop with an end: a change (an edit, a resize, the paper,
 * the zoom, a font arriving) asks for one measure on the next frame; a
 * measure that would draw what is drawn already stops there, and a run of
 * measures with no edit between them is capped, so a layout that cannot
 * settle never spins.
 */
import type { Editor } from "@tiptap/react";
import { type CSSProperties, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { t } from "../../../lib/i18n";
import { PX_PER_PT, pageVariables, paperPoints } from "../../../lib/note-page/geometry";
import {
  type PageZoom,
  refreshPageSettings,
  setPageZoom,
  setPaperPreference,
  usePageSettings,
} from "../../../lib/note-page/preference";
import { SegmentedControl } from "../../ui/SegmentedControl";
import { measurePage, sizeNaturalImages } from "./measure";
import { shownHeadingPages, showPageBreaks, shownPageBreaks } from "./pageBreaks";
import { planPages, sameBreaks, sameHeadings } from "./plan";
import "../../../styles/note-page.css";

/** Measures in a row with no edit between them before the loop gives up. */
const SETTLE_LIMIT = 6;
/** Room kept beside the sheet when it is fitted to the window, in CSS pixels. */
const DESK_PADDING = 24;

function readDuration(name: string, fallback: number) {
  const value = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  const parsed = Number.parseFloat(value);
  if (!Number.isFinite(parsed)) return fallback;
  return value.endsWith("ms") ? parsed : parsed * 1000;
}

/** The title opens the first page, unless the note's first block already is it. */
function titleShown(editor: Editor | null, title: string) {
  const text = title.trim();
  if (!text) return false;
  const first = editor?.state.doc.firstChild;
  return !(
    first?.type.name === "heading" &&
    first.attrs.level === 1 &&
    first.textContent.trim() === text
  );
}

export function PageSheet({
  editor,
  on,
  title,
  children,
}: {
  editor: Editor | null;
  on: boolean;
  title: string;
  children: ReactNode;
}) {
  const settings = usePageSettings();
  const desk = useRef<HTMLDivElement>(null);
  const sheet = useRef<HTMLDivElement>(null);
  const titleRef = useRef<HTMLDivElement>(null);
  const [deskWidth, setDeskWidth] = useState(0);
  const [plan, setPlan] = useState<{ pages: number; tail: number }>({ pages: 1, tail: 0 });
  const [showTitle, setShowTitle] = useState(() => titleShown(editor, title));
  const paperWidth = paperPoints(settings.paper).width * PX_PER_PT;
  const zoom =
    settings.zoom === "fit" && deskWidth > 0
      ? Math.min(1, Math.max(0.3, (deskWidth - 2 * DESK_PADDING) / paperWidth))
      : 1;
  const variables = useMemo(
    () => pageVariables(settings.paper, zoom) as CSSProperties,
    [settings.paper, zoom],
  );

  // The export menu may have chosen a paper while the view was off.
  useEffect(() => {
    if (on) refreshPageSettings();
  }, [on]);

  useEffect(() => {
    const element = desk.current;
    if (!element || !on) return;
    const observer = new ResizeObserver(() => setDeskWidth(element.clientWidth));
    observer.observe(element);
    setDeskWidth(element.clientWidth);
    return () => observer.disconnect();
  }, [on]);

  // A short fade as the sheet appears (occasional, so it may move: the
  // `animate` gate). Opacity only, so reduced motion keeps it; leaving is
  // instant.
  useEffect(() => {
    const element = sheet.current;
    if (!on || !element || typeof element.animate !== "function") return;
    const easing =
      getComputedStyle(document.documentElement).getPropertyValue("--ease-out").trim() ||
      "ease-out";
    element.animate([{ opacity: 0 }, { opacity: 1 }], {
      duration: readDuration("--t-fast", 150),
      easing,
    });
  }, [on]);

  useEffect(() => {
    if (!editor || editor.isDestroyed) return;
    const view = editor.view;
    if (!on) {
      if (shownPageBreaks(view).length || shownHeadingPages(view).length) showPageBreaks(view, []);
      return;
    }
    let frame = 0;
    let timer = 0;
    let settling = 0;
    const measure = () => {
      frame = 0;
      const element = sheet.current;
      if (!element || editor.isDestroyed) return;
      const header = title.trim();
      setShowTitle(titleShown(editor, title));
      const scale = PX_PER_PT * zoom;
      sizeNaturalImages(element);
      const { items, end } = measurePage({
        view,
        sheet: element,
        scale,
        title: titleRef.current,
      });
      const next = planPages(items, { paper: settings.paper, header, end });
      setPlan((current) =>
        current.pages === next.pages && Math.abs(current.tail - next.tail) < 0.25
          ? current
          : { pages: next.pages, tail: next.tail },
      );
      if (
        sameBreaks(shownPageBreaks(view), next.breaks) &&
        sameHeadings(shownHeadingPages(view), next.headings)
      ) {
        settling = 0;
        return;
      }
      settling += 1;
      if (settling > SETTLE_LIMIT) return;
      showPageBreaks(view, next.breaks, next.headings);
      schedule(0);
    };
    const schedule = (delay: number) => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (!frame) frame = window.requestAnimationFrame(measure);
      }, delay);
    };
    const onUpdate = () => {
      settling = 0;
      schedule(80);
    };
    editor.on("update", onUpdate);
    const observer = new ResizeObserver(() => schedule(30));
    if (sheet.current) observer.observe(sheet.current);
    observer.observe(view.dom);
    void document.fonts?.ready.then(() => schedule(0));
    schedule(0);
    return () => {
      editor.off("update", onUpdate);
      observer.disconnect();
      window.clearTimeout(timer);
      if (frame) window.cancelAnimationFrame(frame);
    };
  }, [editor, on, title, settings.paper, zoom]);

  // Leaving the view takes the breaks away with it, even mid-measure.
  useEffect(
    () => () => {
      if (
        editor &&
        !editor.isDestroyed &&
        (shownPageBreaks(editor.view).length || shownHeadingPages(editor.view).length)
      ) {
        showPageBreaks(editor.view, []);
      }
    },
    [editor],
  );

  const paperOptions = useMemo(
    () => [
      { value: "a4" as const, label: t("A4") },
      { value: "letter" as const, label: t("US Letter") },
    ],
    [],
  );
  const zoomOptions = useMemo(
    () => [
      { value: "fit" as const, label: t("Fit") },
      { value: "actual" as const, label: t("100%") },
    ],
    [],
  );

  return (
    <div ref={desk} className="note-page" data-on={on || undefined}>
      {on ? (
        <div className="note-page-controls">
          <SegmentedControl
            aria-label={t("Paper size")}
            value={settings.paper}
            options={paperOptions}
            onValueChange={setPaperPreference}
          />
          <SegmentedControl
            aria-label={t("Zoom")}
            value={settings.zoom}
            options={zoomOptions}
            onValueChange={(value: PageZoom) => setPageZoom(value)}
          />
          <span className="note-page-count">
            {plan.pages === 1 ? t("1 page") : t("{count} pages", { count: plan.pages })}
          </span>
        </div>
      ) : null}
      <div className="note-page-scroll">
        <div
          ref={sheet}
          className="note-page-sheet"
          data-paper={on ? settings.paper : undefined}
          style={on ? variables : undefined}
        >
          {on && showTitle ? (
            <div ref={titleRef} className="note-page-title">
              <span>{title.trim()}</span>
            </div>
          ) : null}
          {children}
          {on ? (
            <div
              className="note-page-tail"
              aria-hidden="true"
              style={{ "--tail": String(plan.tail) } as CSSProperties}
            >
              <span className="note-page-folio">
                {plan.pages} / {plan.pages}
              </span>
            </div>
          ) : null}
        </div>
      </div>
    </div>
  );
}
