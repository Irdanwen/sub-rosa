/**
 * The printed page of a note: paper, margins and type, in points. One file
 * (`geometry.json`) holds the numbers, so the page view shows the pages the
 * PDF export prints (ADR-0176) rather than a lookalike. Until the two branches
 * meet, the PDF writer keeps its own copy, and `note-page-geometry.test.ts`
 * fails the moment the writer is in the tree and disagrees with this file.
 */
import geometry from "./geometry.json";

export type Paper = "a4" | "letter";

export const PAGE = geometry;

/** CSS pixels per point at 100 %: a CSS pixel is 1/96 in, a point 1/72 in. */
export const PX_PER_PT = 96 / 72;

export function paperPoints(paper: Paper): { width: number; height: number } {
  const [width, height] = PAGE.papers[paper];
  return { width, height };
}

/** The block text may fill on one page, in points. */
export function textBox(paper: Paper): { width: number; height: number } {
  const { width, height } = paperPoints(paper);
  return {
    width: width - 2 * PAGE.margin.x,
    height: height - PAGE.margin.top - PAGE.margin.bottom,
  };
}

function rgb([r, g, b]: number[]): string {
  return `rgb(${Math.round(r * 255)} ${Math.round(g * 255)} ${Math.round(b * 255)})`;
}

/** A colour washed toward white, as the PDF tints a callout's ground. */
function wash(colour: number[], share: number): number[] {
  return colour.map((channel) => 1 - share * (1 - channel));
}

/**
 * The page as CSS custom properties, every length a multiple of `--pt` (one
 * point at the chosen zoom), so the sheet is laid out at its size rather than
 * scaled afterwards: text stays sharp and the caret maths stays the browser's.
 */
export function pageVariables(paper: Paper, zoom: number): Record<string, string> {
  const { width, height } = paperPoints(paper);
  const text = textBox(paper);
  const vars: Record<string, string> = {
    "--pt": `${PX_PER_PT * zoom}px`,
    "--page-width": String(width),
    "--page-height": String(height),
    "--page-text-height": String(text.height),
    "--page-margin-x": String(PAGE.margin.x),
    "--page-margin-top": String(PAGE.margin.top),
    "--page-margin-bottom": String(PAGE.margin.bottom),
    "--page-gap": String(PAGE.viewGap),
    "--page-header-size": String(PAGE.header.size),
    "--page-header-baseline": String(PAGE.header.baselineAboveText),
    "--page-header-rule": String(PAGE.header.ruleAboveText),
    "--page-footer-size": String(PAGE.footer.size),
    "--page-footer-baseline": String(PAGE.footer.baselineFromBottom),
    "--page-title-size": String(PAGE.title.size),
    "--page-title-rule": String(PAGE.title.rule),
    "--page-title-rule-at": String(PAGE.title.ruleAt),
    "--page-title-gap": String(PAGE.title.gapAfter),
    "--page-body": String(PAGE.body.size),
    "--page-leading": String(PAGE.body.leading),
    "--page-paragraph-gap": String(PAGE.body.paragraphGap),
    "--page-h1": String(PAGE.headings.sizes[0]),
    "--page-h2": String(PAGE.headings.sizes[1]),
    "--page-h3": String(PAGE.headings.sizes[2]),
    "--page-h1-before": String(PAGE.headings.gapsBefore[0]),
    "--page-h2-before": String(PAGE.headings.gapsBefore[1]),
    "--page-h3-before": String(PAGE.headings.gapsBefore[2]),
    "--page-heading-after": String(PAGE.headings.gapAfter),
    "--page-code": String(PAGE.code.size),
    "--page-code-leading": String(PAGE.code.lineHeight),
    "--page-code-inset": String(PAGE.code.inset),
    "--page-code-pad": String(PAGE.code.pad),
    "--page-code-gap": String(PAGE.code.gapAfter),
    "--page-list-indent": String(PAGE.list.indent),
    "--page-list-bullet": String(PAGE.list.bullet),
    "--page-list-bullet-size": String(PAGE.list.bulletSize),
    "--page-list-check": String(PAGE.list.check),
    "--page-list-check-size": String(PAGE.list.checkSize),
    "--page-list-item-gap": String(PAGE.list.itemGap),
    "--page-list-gap": String(PAGE.list.gapAfter),
    "--page-quote-inset": String(PAGE.quote.inset),
    "--page-quote-bar": String(PAGE.quote.bar),
    "--page-quote-pad": String(PAGE.quote.pad),
    "--page-quote-gap": String(PAGE.quote.gapAfter),
    "--page-callout-left": String(PAGE.callout.insetLeft),
    "--page-callout-right": String(PAGE.callout.insetRight),
    "--page-callout-pad": String(PAGE.callout.pad),
    "--page-callout-bar": String(PAGE.callout.bar),
    "--page-callout-label": String(PAGE.callout.labelSize),
    "--page-callout-label-gap": String(PAGE.callout.labelGap),
    "--page-callout-gap": String(PAGE.callout.gapAfter),
    "--page-details-inset": String(PAGE.details.inset),
    "--page-details-bar": String(PAGE.details.bar),
    "--page-details-summary-gap": String(PAGE.details.gapAfterSummary),
    "--page-details-gap": String(PAGE.details.gapAfter),
    "--page-table": String(PAGE.table.size),
    "--page-cell-pad": String(PAGE.table.cellPad),
    "--page-cell-min": String(PAGE.table.cellMin),
    "--page-table-gap": String(PAGE.table.gapAfter),
    "--page-image-max": String(text.height * PAGE.image.pageShare),
    "--page-image-pad": String(PAGE.image.pad),
    "--page-image-missing": String(PAGE.image.missingHeight),
    "--page-caption": String(PAGE.image.captionSize),
    "--page-caption-pad": String(PAGE.image.captionPad),
    "--page-image-gap": String(PAGE.image.gapAfter),
    "--page-columns-gutter": String(PAGE.columns.gutter),
    "--page-columns-gap": String(PAGE.columns.gapAfter),
    "--page-rule": String(PAGE.rule.height),
    "--page-toc-title": String(PAGE.toc.titleSize),
    "--page-toc-title-gap": String(PAGE.toc.titleGap),
    "--page-toc-indent": String(PAGE.toc.indent),
    "--page-toc-entry-gap": String(PAGE.toc.entryGap[0]),
    "--page-toc-subentry-gap": String(PAGE.toc.entryGap[1]),
    "--page-toc-number": String(PAGE.toc.numberRoom),
    "--page-toc-leader-gap": String(PAGE.toc.leaderGap),
    "--page-toc-gap": String(PAGE.toc.gapAfter),
    "--page-card-pad-y": String(PAGE.linkCard.padY),
    "--page-card-pad-x": String(PAGE.linkCard.padX),
    "--page-card-title": String(PAGE.linkCard.titleSize),
    "--page-card-gap": String(PAGE.linkCard.gapAfter),
    "--page-paper": rgb(PAGE.colours.paper),
    "--page-ink": rgb(PAGE.colours.text),
    "--page-muted": rgb(PAGE.colours.muted),
    "--page-link": rgb(PAGE.colours.link),
    "--page-rule-colour": rgb(PAGE.colours.rule),
    "--page-code-ground": rgb(PAGE.colours.codeGround),
    "--page-highlight": rgb(PAGE.colours.highlight),
    "--page-h1-ink": rgb(PAGE.colours.headings[0]),
    "--page-h2-ink": rgb(PAGE.colours.headings[1]),
    "--page-h3-ink": rgb(PAGE.colours.headings[2]),
  };
  for (const [kind, tint] of Object.entries(PAGE.colours.callouts)) {
    vars[`--page-callout-${kind}`] = rgb(tint);
    vars[`--page-callout-${kind}-ground`] = rgb(wash(tint, PAGE.callout.wash));
  }
  return vars;
}
