/**
 * Where the page view shows one page ending and the next beginning: widget
 * decorations, never nodes, so nothing here reaches the markdown (ADR-0037).
 * Each one is a block of the height that carries the next page's first line to
 * the top of its text block, painted the full width of the sheet: the rest of
 * the page and its folio, the desk between two sheets, then the top margin
 * with the running header.
 *
 * A contents list is one atom, with no position inside it: a break between
 * two of its entries, and the page each heading lands on (the numbers the PDF
 * prints after its dot leaders), are kept beside the decorations for the
 * list's own view to draw (`useContentsPages`).
 *
 * The measurer (`PageSheet`) decides the positions and heights; this plugin
 * only draws them and carries them through edits until the next measure.
 */
import { type Editor, Extension } from "@tiptap/react";
import { useMemo, useSyncExternalStore } from "react";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet, type EditorView } from "@tiptap/pm/view";

export type PageBreakSpec = {
  /** Where the next page begins in the document. */
  pos: number;
  /** Between blocks, inside a line of text, between two table rows, or
   * between two entries of a contents list. */
  context: "block" | "inline" | "row" | "entry";
  /** Points: from the end of the page's content to the next page's text. */
  height: number;
  /** Points from the sheet's left edge to where the break sits. */
  inset: number;
  /** The page that ends here (from 1), and how many there are. */
  page: number;
  pages: number;
  /** The running header of the page that begins. */
  header: string;
  /** Columns of the table a row break sits in. */
  span?: number;
  /** The contents entry a break goes before (`pos` is the list's). */
  entry?: number;
};

/** The page a heading begins on (from 1), by the heading's position. */
export type HeadingPage = { pos: number; page: number };

type PageState = {
  set: DecorationSet;
  /** Breaks inside a contents list, which no widget can reach. */
  entries: PageBreakSpec[];
  headings: HeadingPage[];
};

type PageMeta = { breaks: PageBreakSpec[]; headings: HeadingPage[] };

const EMPTY: PageState = { set: DecorationSet.empty, entries: [], headings: [] };

export const pageBreaksKey = new PluginKey<PageState>("notePageBreaks");

/** What a break draws: the rest of the page, the desk, the next page's top. */
export function pageGapElement(spec: PageBreakSpec): HTMLElement {
  const gap = document.createElement(spec.context === "inline" ? "span" : "div");
  gap.className = "note-page-gap";
  gap.setAttribute("contenteditable", "false");
  gap.setAttribute("aria-hidden", "true");
  gap.dataset.pageGap = String(spec.page);
  gap.style.setProperty("--gap", String(spec.height));
  gap.style.setProperty("--inset", String(spec.inset));
  const band = document.createElement("span");
  band.className = "note-page-gap-band";
  const foot = document.createElement("span");
  foot.className = "note-page-gap-foot";
  const folio = document.createElement("span");
  folio.className = "note-page-folio";
  folio.textContent = `${spec.page} / ${spec.pages}`;
  foot.append(folio);
  const desk = document.createElement("span");
  desk.className = "note-page-gap-desk";
  const head = document.createElement("span");
  head.className = "note-page-gap-head";
  if (spec.header) {
    const title = document.createElement("span");
    title.className = "note-page-running";
    title.textContent = spec.header;
    head.append(title);
  }
  band.append(foot, desk, head);
  gap.append(band);
  if (spec.context !== "row") return gap;
  // Between two rows only a row is valid; one cell across the table holds it.
  const row = document.createElement("tr");
  row.className = "note-page-gap-row";
  const cell = document.createElement("td");
  cell.colSpan = Math.max(1, spec.span ?? 1);
  cell.append(gap);
  row.append(cell);
  return row;
}

function decorations(doc: Parameters<typeof DecorationSet.create>[0], specs: PageBreakSpec[]) {
  return DecorationSet.create(
    doc,
    specs.map((spec) =>
      Decoration.widget(spec.pos, () => pageGapElement(spec), {
        side: -1,
        ignoreSelection: true,
        pageBreak: spec,
        // Rebuilt only when what it draws changes.
        key: `page:${spec.context}:${spec.page}/${spec.pages}:${spec.height.toFixed(1)}:${spec.inset.toFixed(1)}:${spec.span ?? 0}:${spec.header}`,
      }),
    ),
  );
}

export const NotePageBreaks = Extension.create({
  name: "notePageBreaks",
  addProseMirrorPlugins() {
    return [
      new Plugin<PageState>({
        key: pageBreaksKey,
        state: {
          init: () => EMPTY,
          apply(tr, state) {
            const meta = tr.getMeta(pageBreaksKey) as PageMeta | undefined;
            if (meta) {
              const widgets = meta.breaks.filter((spec) => spec.context !== "entry");
              const entries = meta.breaks.filter((spec) => spec.context === "entry");
              if (!widgets.length && !entries.length && !meta.headings.length) return EMPTY;
              return { set: decorations(tr.doc, widgets), entries, headings: meta.headings };
            }
            if (!tr.docChanged) return state;
            // Until the next measure, everything follows the edit.
            const map = (pos: number) => tr.mapping.map(pos);
            return {
              set: state.set.map(tr.mapping, tr.doc),
              entries: state.entries.map((spec) => ({ ...spec, pos: map(spec.pos) })),
              headings: state.headings.map((heading) => ({ ...heading, pos: map(heading.pos) })),
            };
          },
        },
        props: {
          decorations: (state) => pageBreaksKey.getState(state)?.set,
        },
      }),
    ];
  },
});

/** Replaces the breaks shown, and the pages the headings land on; empty
 * lists take them all away. Not an edit: it never enters undo history. */
export function showPageBreaks(
  view: EditorView,
  breaks: PageBreakSpec[],
  headings: HeadingPage[] = [],
) {
  const meta: PageMeta = { breaks, headings };
  view.dispatch(view.state.tr.setMeta(pageBreaksKey, meta).setMeta("addToHistory", false));
}

function order(spec: PageBreakSpec) {
  // A break before a block comes before the breaks inside it.
  return spec.context === "entry" ? 1 + (spec.entry ?? 0) : 0;
}

/** The breaks shown now, as their specs, in document order, for the measurer
 * to compare against. */
export function shownPageBreaks(view: EditorView): PageBreakSpec[] {
  const state = pageBreaksKey.getState(view.state);
  if (!state) return [];
  const widgets = state.set.find().flatMap((decoration) => {
    const spec = (decoration.spec as { pageBreak?: PageBreakSpec }).pageBreak;
    // Where it sits now: an edit since the measure has moved it.
    return spec ? [{ ...spec, pos: decoration.from }] : [];
  });
  return [...widgets, ...state.entries].sort((a, b) => a.pos - b.pos || order(a) - order(b));
}

/** The pages the headings land on, as shown now. */
export function shownHeadingPages(view: EditorView): HeadingPage[] {
  return pageBreaksKey.getState(view.state)?.headings ?? [];
}

/** For a contents list's view: the breaks between its entries, by entry, and
 * the page of each heading by its position; `null` when no page is shown. */
export function useContentsPages(editor: Editor, pos: number | undefined) {
  const state = useSyncExternalStore(
    (onChange) => {
      editor.on("transaction", onChange);
      return () => {
        editor.off("transaction", onChange);
      };
    },
    () => (editor.isDestroyed ? EMPTY : (pageBreaksKey.getState(editor.state) ?? EMPTY)),
  );
  return useMemo(() => {
    const breaks = new Map<number, PageBreakSpec>();
    for (const spec of state.entries) {
      if (spec.pos === pos && spec.entry !== undefined) breaks.set(spec.entry, spec);
    }
    const pages = state.headings.length
      ? new Map(state.headings.map((heading) => [heading.pos, heading.page]))
      : null;
    return { breaks, pages };
  }, [state, pos]);
}
