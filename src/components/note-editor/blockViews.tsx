/**
 * How the note blocks past CommonMark look, in the editor and in reading mode.
 *
 * Every view shows what the node holds and nothing more. Whatever a view
 * keeps for itself (a collapsible being open, the list of headings) lives in
 * React state, never on the node: the file has no place for it.
 *
 * Reading mode is told apart by the editor root's `contenteditable`, in CSS,
 * rather than by re-rendering every view when it changes: a view is not
 * re-rendered when only the editor's editability does.
 */

import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import { NodeViewContent, type NodeViewProps, NodeViewWrapper } from "@tiptap/react";
import type { CentralIconBaseProps } from "central-icons/CentralIconBase";
import { IconArrowUpRight } from "central-icons/IconArrowUpRight";
import { IconChevronRightSmall } from "central-icons/IconChevronRightSmall";
import { IconCircleBanSign } from "central-icons/IconCircleBanSign";
import { IconCircleInfo } from "central-icons/IconCircleInfo";
import { IconExclamationTriangle } from "central-icons/IconExclamationTriangle";
import { IconGlobe } from "central-icons/IconGlobe";
import { IconImageAltText } from "central-icons/IconImageAltText";
import { IconLightBulb } from "central-icons/IconLightBulb";
import { IconListBullets } from "central-icons/IconListBullets";
import { IconMegaphone } from "central-icons/IconMegaphone";
import { IconArrowsZoom } from "central-icons/IconArrowsZoom";
import {
  type ComponentType,
  type PointerEvent as ReactPointerEvent,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { safeExternalUrl } from "../../lib/external-link";
import { t } from "../../lib/i18n";
import { noteAssetUrl } from "../../lib/note-assets";
import {
  CALLOUT_KINDS,
  type CalloutKind,
  calloutKind,
  imageWidth,
  isCardAddress,
} from "../../lib/note-markdown";
import { openExternalUrl } from "../../lib/tauri";
import { EmptyState } from "../ui/EmptyState";
import { type PageBreakSpec, pageGapElement, useContentsPages } from "./page/pageBreaks";
import { normalizeHref } from "./links";
import { acceptReplacement } from "./noteImageInsert";
import { PendingIllustration, ReplacementOffer } from "./IllustrationViews";
import { NoteImageViewer } from "./NoteImageViewer";
import "../../styles/note-blocks.css";

/* ---- Image of the note -------------------------------------------- */

/** The widths offered as one click. Anything between is a drag of an edge,
 * written as the whole percentage the file holds (`{width=N%}`). */
export const IMAGE_WIDTH_PRESETS = [25, 50, 75, 100] as const;

/** 100 % is the picture's own width in the file: no `{width=…}` at all. */
function widthAttribute(width: number | null) {
  return width === null || width >= 100 ? null : width;
}

export function NoteImageView(props: NodeViewProps) {
  const job = String(props.node.attrs.job ?? "");
  // A picture still being made has no file yet: its wait, in its place.
  if (!props.node.attrs.asset && job) {
    return (
      <NodeViewWrapper
        as="figure"
        className="note-image"
        data-selected={props.selected || undefined}
        data-pending=""
      >
        <div className="note-image-row">
          <div className="note-image-frame">
            <PendingIllustration editor={props.editor} job={job} />
          </div>
        </div>
      </NodeViewWrapper>
    );
  }
  return <NoteImageFile {...props} />;
}

function NoteImageFile({ node, updateAttributes, selected, editor, getPos }: NodeViewProps) {
  const asset = String(node.attrs.asset ?? "");
  const alt = String(node.attrs.alt ?? "");
  const width = imageWidth(node.attrs.width);
  // Keyed by the id, so a node pointed at another picture tries again.
  const [missingAsset, setMissingAsset] = useState<string | null>(null);
  const [caption, setCaption] = useState(alt);
  // The width under the pointer while an edge is dragged; written once, on
  // release, so a drag is one step of undo rather than a hundred.
  const [draft, setDraft] = useState<number | null>(null);
  const [viewing, setViewing] = useState(false);
  const figureRef = useRef<HTMLDivElement>(null);
  useEffect(() => setCaption(alt), [alt]);
  const missing = missingAsset === asset;
  const shown = draft ?? width;
  // The width sizes the picture, not the figure: a caption keeps the whole
  // line to be read and typed on, which a phone needs.
  const frame = shown === null ? undefined : { width: `${shown}%` };

  const commitCaption = () => {
    if (caption !== alt) updateAttributes({ alt: caption });
  };

  /** Drag an edge. The picture stays centred, so it grows by both sides: the
   * width is twice the pointer's distance from the middle. */
  const startResize = (event: ReactPointerEvent<HTMLSpanElement>) => {
    const figure = figureRef.current;
    if (!figure || !editor.isEditable) return;
    event.preventDefault();
    event.stopPropagation();
    const box = figure.getBoundingClientRect();
    const middle = box.left + box.width / 2;
    const widthAt = (x: number) =>
      imageWidth(((Math.abs(x - middle) * 2) / Math.max(box.width, 1)) * 100) ?? 100;
    const move = (moved: PointerEvent) => setDraft(widthAt(moved.clientX));
    const stop = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", release);
      window.removeEventListener("pointercancel", cancel);
      setDraft(null);
    };
    const release = (released: PointerEvent) => {
      stop();
      updateAttributes({ width: widthAttribute(widthAt(released.clientX)) });
    };
    // A drag the system takes back (a gesture, a window change) writes
    // nothing: the picture keeps the width it had.
    const cancel = () => stop();
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", release);
    window.addEventListener("pointercancel", cancel);
  };

  return (
    <NodeViewWrapper
      as="figure"
      className="note-image"
      data-selected={selected || undefined}
      data-width={width ?? undefined}
      data-resizing={draft !== null || undefined}
    >
      <div ref={figureRef} className="note-image-row">
        <div className="note-image-frame" style={frame}>
          {missing ? (
            // Honest about where the picture is: on another device, on its way.
            <div className="note-image-missing" role="img" aria-label={alt || t("Image")}>
              <IconImageAltText aria-hidden="true" />
              <span className="note-image-missing-title">
                {t("This image is not on this device yet")}
              </span>
              <span className="note-image-missing-hint">
                {t("It appears here once your devices have synced.")}
              </span>
            </div>
          ) : (
            // biome-ignore lint/a11y/useKeyWithClickEvents: the keyboard opens the viewer from the image tools
            <img
              src={noteAssetUrl(asset)}
              alt={alt}
              draggable={false}
              onError={() => setMissingAsset(asset)}
              onDoubleClick={() => setViewing(true)}
              // Reading, a click is a request to look closer: there is no
              // caret to place.
              onClick={() => {
                if (!editor.isEditable) setViewing(true);
              }}
            />
          )}
          {missing ? null : (
            <>
              <span
                className="note-image-edge"
                data-side="left"
                contentEditable={false}
                aria-hidden="true"
                onPointerDown={startResize}
              />
              <span
                className="note-image-edge"
                data-side="right"
                contentEditable={false}
                aria-hidden="true"
                onPointerDown={startResize}
              />
            </>
          )}
          {draft !== null ? (
            <span className="note-image-width-readout" contentEditable={false}>
              {t("{width} %", { width: draft })}
            </span>
          ) : null}
        </div>
      </div>
      {selected ? (
        <div
          className="note-image-tools"
          role="toolbar"
          aria-label={t("Image width")}
          contentEditable={false}
          // Keeps the click from moving the selection off the picture.
          onMouseDown={(event) => event.preventDefault()}
        >
          {IMAGE_WIDTH_PRESETS.map((preset) => {
            const active = (width ?? 100) === preset;
            return (
              <button
                key={preset}
                type="button"
                aria-pressed={active}
                data-active={active || undefined}
                onClick={() => updateAttributes({ width: widthAttribute(preset) })}
              >
                {t("{width} %", { width: preset })}
              </button>
            );
          })}
          {missing ? null : (
            <>
              <span className="divider" aria-hidden="true" />
              <button
                type="button"
                aria-label={t("View the image")}
                title={t("View the image")}
                onClick={() => setViewing(true)}
              >
                <IconArrowsZoom aria-hidden="true" />
              </button>
            </>
          )}
        </div>
      ) : null}
      <input
        className="note-image-caption-input"
        value={caption}
        placeholder={t("Add a caption")}
        aria-label={t("Image caption")}
        onChange={(event) => setCaption(event.target.value)}
        onBlur={commitCaption}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            commitCaption();
          }
        }}
      />
      {alt ? <figcaption className="note-image-caption">{alt}</figcaption> : null}
      <ReplacementOffer
        editor={editor}
        asset={asset}
        onAccept={(next) => acceptReplacement(editor, getPos(), next)}
      />
      {viewing ? (
        <NoteImageViewer asset={asset} caption={alt} onClose={() => setViewing(false)} />
      ) : null}
    </NodeViewWrapper>
  );
}

/* ---- Callout ------------------------------------------------------- */

export const CALLOUT_ICONS: Record<CalloutKind, ComponentType<CentralIconBaseProps>> = {
  note: IconCircleInfo,
  tip: IconLightBulb,
  important: IconMegaphone,
  warning: IconExclamationTriangle,
  caution: IconCircleBanSign,
};

/** Each kind's label, as literal `t()` calls so the catalog finds them. */
export function calloutLabel(kind: CalloutKind): string {
  switch (kind) {
    case "tip":
      return t("Tip");
    case "important":
      return t("Important");
    case "warning":
      return t("Warning");
    case "caution":
      return t("Caution");
    default:
      return t("Info");
  }
}

export function CalloutView({ node, updateAttributes, editor }: NodeViewProps) {
  const kind = calloutKind(node.attrs.kind);
  const Icon = CALLOUT_ICONS[kind];
  const next = CALLOUT_KINDS[(CALLOUT_KINDS.indexOf(kind) + 1) % CALLOUT_KINDS.length];
  return (
    <NodeViewWrapper as="aside" className="note-callout" data-kind={kind}>
      <button
        type="button"
        className="note-callout-label"
        contentEditable={false}
        title={t("Change to {kind}", { kind: calloutLabel(next) })}
        onClick={() => {
          if (editor.isEditable) updateAttributes({ kind: next });
        }}
      >
        <Icon aria-hidden="true" />
        <span>{calloutLabel(kind)}</span>
      </button>
      <NodeViewContent className="note-callout-body" />
    </NodeViewWrapper>
  );
}

/* ---- Collapsible --------------------------------------------------- */

export function DetailsView({ editor }: NodeViewProps) {
  // Opens unfolded when the note opens for writing, so what is typed can be
  // seen, and folded when it opens for reading. Switching modes afterwards
  // keeps whatever the reader chose: the fold is theirs, not the mode's.
  const [open, setOpen] = useState(() => editor.isEditable);
  return (
    <NodeViewWrapper className="note-details" data-open={open ? "true" : "false"}>
      <button
        type="button"
        className="note-details-toggle"
        contentEditable={false}
        aria-expanded={open}
        aria-label={open ? t("Collapse") : t("Expand")}
        onClick={() => setOpen((value) => !value)}
      >
        <IconChevronRightSmall aria-hidden="true" />
      </button>
      <NodeViewContent className="note-details-content" />
    </NodeViewWrapper>
  );
}

/* ---- Page break ---------------------------------------------------- */

export function PageBreakView({ selected }: NodeViewProps) {
  return (
    <NodeViewWrapper className="note-page-break" data-selected={selected || undefined}>
      <span>{t("Page break")}</span>
    </NodeViewWrapper>
  );
}

/* ---- Table of contents --------------------------------------------- */

type TocEntry = { level: number; text: string; pos: number };

export function headingsOf(doc: ProseMirrorNode): TocEntry[] {
  const entries: TocEntry[] = [];
  doc.descendants((child, pos) => {
    if (child.type.name === "heading") {
      const text = child.textContent.trim();
      if (text) entries.push({ level: Number(child.attrs.level) || 1, text, pos });
      return false;
    }
    return true;
  });
  return entries;
}

function sameEntries(a: TocEntry[], b: TocEntry[]) {
  return (
    a.length === b.length &&
    a.every(
      (entry, index) =>
        entry.level === b[index].level &&
        entry.text === b[index].text &&
        entry.pos === b[index].pos,
    )
  );
}

/** In the page view, a page ending between two entries of the list. */
function ContentsPageGap({ spec }: { spec: PageBreakSpec }) {
  const ref = useRef<HTMLLIElement>(null);
  useLayoutEffect(() => {
    ref.current?.replaceChildren(pageGapElement(spec));
  }, [spec]);
  return <li ref={ref} className="note-page-gap-entry" aria-hidden="true" />;
}

export function TableOfContentsView({ editor, selected, getPos }: NodeViewProps) {
  const [entries, setEntries] = useState(() => headingsOf(editor.state.doc));
  // The page view's numbers and breaks; none outside it.
  const paged = useContentsPages(editor, getPos());
  useEffect(() => {
    const refresh = () =>
      setEntries((current) => {
        const next = headingsOf(editor.state.doc);
        return sameEntries(current, next) ? current : next;
      });
    editor.on("update", refresh);
    return () => {
      editor.off("update", refresh);
    };
  }, [editor]);

  return (
    <NodeViewWrapper
      as="nav"
      className="note-toc"
      data-selected={selected || undefined}
      aria-label={t("Contents")}
    >
      <div className="note-toc-title" contentEditable={false}>
        <IconListBullets aria-hidden="true" />
        <span>{t("Contents")}</span>
      </div>
      {entries.length ? (
        <ol className="note-toc-list" contentEditable={false}>
          {entries.flatMap((entry, index) => {
            const gap = paged.breaks.get(index);
            const page = paged.pages?.get(entry.pos);
            const item = (
              <li key={`${entry.pos}-${entry.text}`} data-level={entry.level}>
                <button
                  type="button"
                  onClick={() => {
                    const target = editor.view.nodeDOM(entry.pos);
                    if (target instanceof HTMLElement) target.scrollIntoView({ block: "start" });
                  }}
                >
                  <span className="note-toc-text">{entry.text}</span>
                  {page !== undefined ? (
                    <>
                      <span className="note-toc-leader" aria-hidden="true" />
                      <span className="note-toc-page">{page}</span>
                    </>
                  ) : null}
                </button>
              </li>
            );
            return gap ? [<ContentsPageGap key={`gap-${gap.page}`} spec={gap} />, item] : [item];
          })}
        </ol>
      ) : (
        <div contentEditable={false}>
          <EmptyState size="compact" title={t("The headings you add appear here.")} />
        </div>
      )}
    </NodeViewWrapper>
  );
}

/* ---- Link card ----------------------------------------------------- */

function hostOf(href: string) {
  try {
    return new URL(href).hostname.replace(/^www\./, "");
  } catch {
    return href;
  }
}

export function LinkCardView(props: NodeViewProps) {
  const href = String(props.node.attrs.href ?? "");
  // A card inserted from the palette has no address yet: it asks for one.
  if (!href) return <LinkCardField {...props} />;
  return <LinkCard href={href} selected={props.selected} />;
}

function LinkCard({ href, selected }: { href: string; selected: boolean }) {
  const safe = safeExternalUrl(href);
  return (
    <NodeViewWrapper className="note-link-card" data-selected={selected || undefined}>
      <span className="note-link-card-icon" contentEditable={false}>
        <IconGlobe aria-hidden="true" />
      </span>
      <span className="note-link-card-text" contentEditable={false}>
        <span className="note-link-card-host">{hostOf(href)}</span>
        <span className="note-link-card-url">{href}</span>
      </span>
      <button
        type="button"
        className="note-link-card-open"
        contentEditable={false}
        disabled={!safe}
        aria-label={t("Open link")}
        title={safe ? t("Open link") : t("Only secure links can be opened")}
        onClick={() => {
          if (safe) void openExternalUrl(safe.href);
        }}
      >
        <IconArrowUpRight aria-hidden="true" />
      </button>
    </NodeViewWrapper>
  );
}

/**
 * The address field of a card that has none. A card is a web address
 * (`<https://…>`), so anything else is refused here with the reason rather
 * than written as a card the file would turn back into text. Leaving the
 * field empty takes the card away: an empty card writes nothing.
 */
function LinkCardField({ editor, getPos, deleteNode }: NodeViewProps) {
  const [draft, setDraft] = useState("");
  const [refused, setRefused] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  const leave = () => {
    const pos = getPos();
    if (typeof pos === "number") editor.commands.focus(pos + 1);
  };
  const commit = () => {
    const href = normalizeHref(draft);
    if (!href || !isCardAddress(href)) {
      setRefused(true);
      return;
    }
    const pos = getPos();
    if (typeof pos !== "number") return;
    editor
      .chain()
      .command(({ tr }) => {
        tr.setNodeAttribute(pos, "href", href);
        return true;
      })
      .focus(pos + 1)
      .run();
  };

  return (
    <NodeViewWrapper className="note-link-card note-link-card-field">
      <span className="note-link-card-icon" contentEditable={false}>
        <IconGlobe aria-hidden="true" />
      </span>
      <span className="note-link-card-text" contentEditable={false}>
        <input
          ref={inputRef}
          type="url"
          value={draft}
          placeholder={t("Paste a web address")}
          aria-label={t("Link card address")}
          aria-invalid={refused || undefined}
          onChange={(event) => {
            setDraft(event.target.value);
            setRefused(false);
          }}
          onBlur={() => {
            if (!draft.trim()) deleteNode();
          }}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              commit();
            } else if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              leave();
              deleteNode();
            }
          }}
        />
        {refused ? (
          <span className="note-link-card-refused" role="alert">
            {t("A card holds a web address starting with https:// or http://.")}
          </span>
        ) : null}
      </span>
    </NodeViewWrapper>
  );
}
