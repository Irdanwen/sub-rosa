// The part of mdast (https://github.com/syntax-tree/mdast) the chat renders:
// CommonMark, plus GFM's tables, task items, strikethrough, autolinks and
// footnotes. The vendored parser returns these shapes (ADR-0179).

export type Point = { line: number; column: number; offset?: number };
export type Position = { start: Point; end: Point };

type Base = { position?: Position };

export type Text = Base & { type: "text"; value: string };
export type InlineCode = Base & { type: "inlineCode"; value: string };
export type Html = Base & { type: "html"; value: string };
export type Break = Base & { type: "break" };
export type Emphasis = Base & { type: "emphasis"; children: Phrasing[] };
export type Strong = Base & { type: "strong"; children: Phrasing[] };
export type Delete = Base & { type: "delete"; children: Phrasing[] };
export type Link = Base & {
  type: "link";
  url: string;
  title?: string | null;
  children: Phrasing[];
};
export type Image = Base & { type: "image"; url: string; alt?: string | null };
export type LinkReference = Base & {
  type: "linkReference";
  identifier: string;
  label?: string | null;
  referenceType: "full" | "collapsed" | "shortcut";
  children: Phrasing[];
};
export type ImageReference = Base & {
  type: "imageReference";
  identifier: string;
  alt?: string | null;
};
export type FootnoteReference = Base & {
  type: "footnoteReference";
  identifier: string;
  label?: string | null;
};

export type Phrasing =
  | Text
  | InlineCode
  | Html
  | Break
  | Emphasis
  | Strong
  | Delete
  | Link
  | Image
  | LinkReference
  | ImageReference
  | FootnoteReference;

export type Paragraph = Base & { type: "paragraph"; children: Phrasing[] };
export type Heading = Base & {
  type: "heading";
  depth: 1 | 2 | 3 | 4 | 5 | 6;
  children: Phrasing[];
};
export type ThematicBreak = Base & { type: "thematicBreak" };
export type Blockquote = Base & { type: "blockquote"; children: Block[] };
export type ListItem = Base & {
  type: "listItem";
  checked?: boolean | null;
  spread?: boolean | null;
  children: Block[];
};
export type List = Base & {
  type: "list";
  ordered?: boolean | null;
  start?: number | null;
  spread?: boolean | null;
  children: ListItem[];
};
export type Code = Base & {
  type: "code";
  lang?: string | null;
  meta?: string | null;
  value: string;
};
export type TableCell = Base & { type: "tableCell"; children: Phrasing[] };
export type TableRow = Base & { type: "tableRow"; children: TableCell[] };
export type Table = Base & {
  type: "table";
  align?: Array<"left" | "right" | "center" | null> | null;
  children: TableRow[];
};
export type Definition = Base & {
  type: "definition";
  identifier: string;
  url: string;
  title?: string | null;
};
export type FootnoteDefinition = Base & {
  type: "footnoteDefinition";
  identifier: string;
  label?: string | null;
  children: Block[];
};

export type Block =
  | Paragraph
  | Heading
  | ThematicBreak
  | Blockquote
  | List
  | Code
  | Html
  | Table
  | Definition
  | FootnoteDefinition;

export type Root = Base & { type: "root"; children: Block[] };
