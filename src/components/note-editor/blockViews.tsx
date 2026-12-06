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
import { type ComponentType, useEffect, useState } from "react";
import { safeExternalUrl } from "../../lib/external-link";
import { t } from "../../lib/i18n";
import { noteAssetUrl } from "../../lib/note-assets";
import { CALLOUT_KINDS, type CalloutKind, calloutKind, imageWidth } from "../../lib/note-markdown";
import { openExternalUrl } from "../../lib/tauri";
import { EmptyState } from "../ui/EmptyState";
import "../../styles/note-blocks.css";

/* ---- Image of the note -------------------------------------------- */

export function NoteImageView({ node, updateAttributes, selected }: NodeViewProps) {
  const asset = String(node.attrs.asset ?? "");
  const alt = String(node.attrs.alt ?? "");
  const width = imageWidth(node.attrs.width);
  // Keyed by the id, so a node pointed at another picture tries again.
  const [missingAsset, setMissingAsset] = useState<string | null>(null);
  const [caption, setCaption] = useState(alt);
  useEffect(() => setCaption(alt), [alt]);
  const missing = missingAsset === asset;
  // The width sizes the picture, not the figure: a caption keeps the whole
  // line to be read and typed on, which a phone needs.
  const frame = width === null ? undefined : { width: `${width}%` };

  const commitCaption = () => {
    if (caption !== alt) updateAttributes({ alt: caption });
  };

  return (
    <NodeViewWrapper
      as="figure"
      className="note-image"
      data-selected={selected || undefined}
      data-width={width ?? undefined}
    >
      {missing ? (
        // Honest about where the picture is: on another device, on its way.
        <div className="note-image-missing" role="img" aria-label={alt || t("Image")} style={frame}>
          <IconImageAltText aria-hidden="true" />
          <span className="note-image-missing-title">
            {t("This image is not on this device yet")}
          </span>
          <span className="note-image-missing-hint">
            {t("It appears here once your devices have synced.")}
          </span>
        </div>
      ) : (
        <img
          src={noteAssetUrl(asset)}
          style={frame}
          alt={alt}
          draggable={false}
          onError={() => setMissingAsset(asset)}
        />
      )}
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
    </NodeViewWrapper>
  );
}

/* ---- Callout ------------------------------------------------------- */

const CALLOUT_ICONS: Record<CalloutKind, ComponentType<CentralIconBaseProps>> = {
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

export function TableOfContentsView({ editor, selected }: NodeViewProps) {
  const [entries, setEntries] = useState(() => headingsOf(editor.state.doc));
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
          {entries.map((entry) => (
            <li key={`${entry.pos}-${entry.text}`} data-level={entry.level}>
              <button
                type="button"
                onClick={() => {
                  const target = editor.view.nodeDOM(entry.pos);
                  if (target instanceof HTMLElement) target.scrollIntoView({ block: "start" });
                }}
              >
                {entry.text}
              </button>
            </li>
          ))}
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

export function LinkCardView({ node, selected }: NodeViewProps) {
  const href = String(node.attrs.href ?? "");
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
