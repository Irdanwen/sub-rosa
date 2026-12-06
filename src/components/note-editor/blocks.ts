/**
 * The note blocks past CommonMark: an image of the note, a callout, a
 * collapsible, columns, a page break, a table of contents and a link card.
 *
 * Each one exists here only because `note-markdown.ts` writes it and reads it
 * back (`spec/note-controls-must-serialize.md`), and the round-trip suite
 * builds its schema from these same definitions through
 * `noteSchemaExtensions()`. The attributes are exactly what the file can say:
 * nothing a view keeps (a collapsible being open, a heading list) is stored on
 * a node, because the next blur would write it nowhere.
 *
 * The views live in `blockViews.tsx`. They are only for showing and lightly
 * editing a block; inserting one (the palette, the toolbar, paste) is the
 * editor's job and comes after.
 */

import { mergeAttributes, Node } from "@tiptap/react";
import { ReactNodeViewRenderer } from "@tiptap/react";
import {
  CalloutView,
  DetailsView,
  LinkCardView,
  NoteImageView,
  PageBreakView,
  TableOfContentsView,
} from "./blockViews";
import { calloutKind, imageWidth } from "../../lib/note-markdown";

/** An image the note keeps (ADR-0171), named by an id, never by a path. */
export const NoteImage = Node.create({
  name: "noteImage",
  group: "block",
  atom: true,
  draggable: true,
  selectable: true,
  addAttributes() {
    return {
      asset: { default: "" },
      /** The generation this picture is waiting on, while it has no file. */
      job: { default: "" },
      alt: { default: "" },
      width: {
        default: null,
        parseHTML: (element) => imageWidth(Number(element.getAttribute("data-width"))),
      },
    };
  },
  parseHTML() {
    return [
      {
        tag: "figure[data-note-image]",
        getAttrs: (element) => ({
          asset: element.getAttribute("data-note-image") ?? "",
          job: element.getAttribute("data-note-job") ?? "",
          alt: element.querySelector("img")?.getAttribute("alt") ?? "",
        }),
      },
    ];
  },
  renderHTML({ node }) {
    const width = imageWidth(node.attrs.width);
    return [
      "figure",
      {
        "data-note-image": node.attrs.asset,
        ...(node.attrs.job ? { "data-note-job": node.attrs.job } : {}),
        ...(width === null ? {} : { "data-width": String(width) }),
      },
      ["img", { alt: node.attrs.alt }],
    ];
  },
  addNodeView() {
    return ReactNodeViewRenderer(NoteImageView);
  },
});

/** A GFM alert: a quote that says what kind of thing it is. */
export const Callout = Node.create({
  name: "callout",
  group: "block",
  content: "block+",
  defining: true,
  addAttributes() {
    return {
      kind: {
        default: "note",
        parseHTML: (element) => calloutKind(element.getAttribute("data-callout")),
      },
    };
  },
  parseHTML() {
    return [{ tag: "aside[data-callout]" }];
  },
  renderHTML({ node, HTMLAttributes }) {
    return [
      "aside",
      mergeAttributes(HTMLAttributes, { "data-callout": calloutKind(node.attrs.kind) }),
      0,
    ];
  },
  addNodeView() {
    return ReactNodeViewRenderer(CalloutView);
  },
});

/** The summary line of a collapsible: plain text, as the file holds it. */
export const DetailsSummary = Node.create({
  name: "detailsSummary",
  content: "text*",
  marks: "",
  defining: true,
  isolating: true,
  parseHTML() {
    return [{ tag: "summary" }, { tag: "div[data-details-summary]" }];
  },
  // A `div`, not a `summary`: the view is not a `<details>`, and a summary
  // outside one is left to each webview's own idea of a disclosure marker.
  renderHTML() {
    return ["div", { "data-details-summary": "", class: "note-details-summary" }, 0];
  },
});

/** A collapsible: a summary, then the blocks it hides. Open or closed is the
 * reader's state, not the note's, so it is not an attribute. */
export const Details = Node.create({
  name: "details",
  group: "block",
  content: "detailsSummary block+",
  defining: true,
  parseHTML() {
    return [{ tag: "details" }];
  },
  renderHTML({ HTMLAttributes }) {
    return ["details", mergeAttributes(HTMLAttributes, { open: "open" }), 0];
  },
  addNodeView() {
    return ReactNodeViewRenderer(DetailsView);
  },
});

export const Column = Node.create({
  name: "column",
  content: "block+",
  isolating: true,
  defining: true,
  parseHTML() {
    return [{ tag: "div[data-note-column]" }];
  },
  renderHTML({ HTMLAttributes }) {
    return [
      "div",
      mergeAttributes(HTMLAttributes, { "data-note-column": "", class: "note-column" }),
      0,
    ];
  },
});

/** Columns side by side; on a narrow screen they stack (`note-blocks.css`). */
export const Columns = Node.create({
  name: "columns",
  group: "block",
  content: "column+",
  defining: true,
  parseHTML() {
    return [{ tag: "div[data-note-columns]" }];
  },
  renderHTML({ node, HTMLAttributes }) {
    return [
      "div",
      mergeAttributes(HTMLAttributes, {
        "data-note-columns": String(node.childCount),
        class: "note-columns",
      }),
      0,
    ];
  },
});

export const PageBreak = Node.create({
  name: "pageBreak",
  group: "block",
  atom: true,
  selectable: true,
  parseHTML() {
    return [{ tag: "div[data-page-break]" }];
  },
  renderHTML() {
    return ["div", { "data-page-break": "" }];
  },
  addNodeView() {
    return ReactNodeViewRenderer(PageBreakView);
  },
});

/** Holds nothing: the headings are read off the note each time it is shown. */
export const TableOfContents = Node.create({
  name: "tableOfContents",
  group: "block",
  atom: true,
  selectable: true,
  parseHTML() {
    return [{ tag: "nav[data-note-toc]" }];
  },
  renderHTML() {
    return ["nav", { "data-note-toc": "" }];
  },
  addNodeView() {
    return ReactNodeViewRenderer(TableOfContentsView);
  },
});

/** A link given a line of its own, shown as a card. Nothing is fetched to
 * fill it: the card is the address, read well. */
export const LinkCard = Node.create({
  name: "linkCard",
  group: "block",
  atom: true,
  selectable: true,
  draggable: true,
  addAttributes() {
    return { href: { default: "" } };
  },
  parseHTML() {
    return [
      {
        tag: "div[data-link-card]",
        getAttrs: (element) => ({ href: element.getAttribute("data-link-card") ?? "" }),
      },
    ];
  },
  renderHTML({ node }) {
    return ["div", { "data-link-card": node.attrs.href }];
  },
  addNodeView() {
    return ReactNodeViewRenderer(LinkCardView);
  },
});

/** Every block above, in the order the vocabulary lists them. */
export function noteBlockExtensions() {
  return [
    NoteImage,
    Callout,
    DetailsSummary,
    Details,
    Column,
    Columns,
    PageBreak,
    TableOfContents,
    LinkCard,
  ];
}
