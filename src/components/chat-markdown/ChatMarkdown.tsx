import { IconPageText } from "central-icons/IconPageText";
import { Fragment, memo, type ReactNode, useEffect, useId, useMemo, useState } from "react";
import { repairContractionSpacing } from "../../lib/agent-chat-runtime";
import {
  type ChatDocument,
  codeOf,
  type FenceRender,
  resolveFence,
} from "../../lib/chat-markdown/fences";
import type {
  Block,
  Code,
  Definition,
  FootnoteDefinition,
  List,
  ListItem,
  Phrasing,
  Root,
  Table,
} from "../../lib/chat-markdown/mdast";
import {
  chatMarkdownParser,
  loadChatMarkdownParser,
  onChatMarkdownParserLoaded,
} from "../../lib/chat-markdown/parser";
import { isFilePath, splitPaths } from "../../lib/chat-markdown/paths";
import { safeExternalHref } from "../../lib/external-link";
import { highlightText } from "../../lib/highlight-text";
import { t } from "../../lib/i18n";
import { openExternalUrl } from "../../lib/tauri";
import { ChatBlockSkeleton, ChatBlockView } from "../chat-blocks/ChatBlockView";
import { HighlightedCode } from "../chat/HighlightedCode";
import { ChatCopyButton } from "./ChatCopyButton";
import "../../styles/chat-markdown.css";

export type ChatMarkdownProps = {
  markdown: string;
  /** True while the reply is still arriving: an open `subrosa:*` fence then
   * holds its card's skeleton instead of flashing half-written JSON. */
  streaming?: boolean;
  /** Find-in-conversation: matches are marked in prose and code alike. */
  highlight?: string;
  /** Repairs the gateway's dropped space after a contraction, in assistant
   * prose only, never in code or in the person's own words. */
  repairProse?: boolean;
  /** Saves a `subrosa:document` as a note. Without it there is no such
   * button: a surface that cannot save does not offer to. */
  onSaveDocument?: (document: ChatDocument) => void;
  /** Turns an absolute file path into something richer (a file card). */
  renderPath?: (path: string) => ReactNode;
  /** Takes a fenced block before the defaults do; `undefined` declines. */
  renderFence?: (node: Code, streaming: boolean) => ReactNode | undefined;
  /** False inside a document: a document holds text, never cards. */
  chatBlocks?: boolean;
  className?: string;
};

/**
 * A reply, read as CommonMark and GFM by a proven parser and drawn as React
 * elements (ADR-0179). No HTML from the reply ever reaches the page: raw HTML
 * shows as the text it is, links open only through the app's link gate, and
 * pictures in a reply are links, never fetched.
 */
export const ChatMarkdown = memo(function ChatMarkdown(props: ChatMarkdownProps) {
  const parse = useChatMarkdownParser();
  // Footnote anchors are scoped to the reply: a conversation shows many.
  const scope = useId();
  const { markdown } = props;
  const tree = useMemo(
    () => (parse ? parse(markdown.replace(/\r\n?/g, "\n")) : null),
    [parse, markdown],
  );
  const className = props.className ? `chat-md ${props.className}` : "chat-md";
  if (!tree) {
    return (
      <div className={className} data-pending="">
        {plainParagraphs(markdown)}
      </div>
    );
  }
  return <div className={className}>{renderRoot(tree, markdown, props, scope)}</div>;
});

/** The parser, asked for on first use; null for the moment it loads. */
function useChatMarkdownParser() {
  const [parse, setParse] = useState(() => chatMarkdownParser());
  useEffect(() => {
    if (parse) return;
    const stop = onChatMarkdownParserLoaded(() => setParse(() => chatMarkdownParser()));
    void loadChatMarkdownParser().catch(() => undefined);
    return stop;
  }, [parse]);
  return parse;
}

function plainParagraphs(markdown: string) {
  return markdown
    .split(/\n{2,}/)
    .filter((part) => part.trim())
    .map((part, index) => (
      // biome-ignore lint/suspicious/noArrayIndexKey: a placeholder for one frame, never reordered
      <p key={index}>{part}</p>
    ));
}

type Context = ChatMarkdownProps & {
  source: string;
  definitions: Map<string, Definition>;
  footnotes: FootnoteDefinition[];
  scope: string;
};

function renderRoot(
  tree: Root,
  source: string,
  props: ChatMarkdownProps,
  scope: string,
): ReactNode {
  const definitions = new Map<string, Definition>();
  const footnotes: FootnoteDefinition[] = [];
  for (const node of tree.children) {
    if (node.type === "definition") definitions.set(node.identifier, node);
    if (node.type === "footnoteDefinition") footnotes.push(node);
  }
  const context: Context = { ...props, source, definitions, footnotes, scope };
  return (
    <>
      {renderBlocks(tree.children, context, "b")}
      {footnotes.length > 0 ? (
        <ol className="chat-md-footnotes">
          {footnotes.map((note) => (
            <li key={note.identifier} id={footnoteId(context.scope, note.identifier)}>
              {renderBlocks(note.children, context, `fn-${note.identifier}`)}
            </li>
          ))}
        </ol>
      ) : null}
    </>
  );
}

function footnoteId(scope: string, identifier: string) {
  return `chat-md-fn-${scope.replace(/[^A-Za-z0-9_-]/g, "")}-${identifier.replace(/[^A-Za-z0-9_-]/g, "-")}`;
}

function renderBlocks(nodes: Block[], context: Context, key: string): ReactNode[] {
  return nodes.map((node, index) => renderBlock(node, context, `${key}.${index}`));
}

function renderBlock(node: Block, context: Context, key: string): ReactNode {
  switch (node.type) {
    case "paragraph":
      return <p key={key}>{renderPhrasing(node.children, context, key)}</p>;
    case "heading": {
      const content = renderPhrasing(node.children, context, key);
      // The reply sits under the conversation's own heading: its levels
      // start one lower, and the depth it was written at stays readable.
      const depth = node.depth;
      if (depth === 1)
        return (
          <h2 key={key} data-depth={depth}>
            {content}
          </h2>
        );
      if (depth === 2)
        return (
          <h3 key={key} data-depth={depth}>
            {content}
          </h3>
        );
      if (depth === 3)
        return (
          <h4 key={key} data-depth={depth}>
            {content}
          </h4>
        );
      if (depth === 4)
        return (
          <h5 key={key} data-depth={depth}>
            {content}
          </h5>
        );
      return (
        <h6 key={key} data-depth={depth}>
          {content}
        </h6>
      );
    }
    case "thematicBreak":
      return <hr key={key} />;
    case "blockquote":
      return <blockquote key={key}>{renderBlocks(node.children, context, key)}</blockquote>;
    case "list":
      return renderList(node, context, key);
    case "code":
      return renderCode(node, context, key);
    case "html":
      // Raw HTML is text here: the reply cannot inject markup.
      return (
        <p key={key} className="chat-md-raw">
          {mark(node.value, context, key)}
        </p>
      );
    case "table":
      return renderTable(node, context, key);
    case "definition":
    case "footnoteDefinition":
      return null;
    default:
      return null;
  }
}

function renderList(node: List, context: Context, key: string): ReactNode {
  const loose = Boolean(node.spread) || node.children.some((item) => item.spread);
  const items = node.children.map((item, index) =>
    renderListItem(item, loose, context, `${key}.${index}`),
  );
  if (node.ordered) {
    const start = node.start ?? 1;
    return (
      <ol key={key} start={start === 1 ? undefined : start}>
        {items}
      </ol>
    );
  }
  return <ul key={key}>{items}</ul>;
}

function renderListItem(item: ListItem, loose: boolean, context: Context, key: string): ReactNode {
  // A tight list keeps its items' text on the marker line, as GFM does.
  const content = item.children.map((child, index) => {
    const slot = `${key}.${index}`;
    return !loose && child.type === "paragraph" ? (
      <Fragment key={slot}>{renderPhrasing(child.children, context, slot)}</Fragment>
    ) : (
      renderBlock(child, context, slot)
    );
  });
  if (typeof item.checked === "boolean") {
    return (
      <li key={key} className="chat-md-task" data-checked={item.checked || undefined}>
        <input type="checkbox" checked={item.checked} disabled readOnly />
        <span className="chat-md-task-body">{content}</span>
      </li>
    );
  }
  return <li key={key}>{content}</li>;
}

function renderCode(node: Code, context: Context, key: string): ReactNode {
  const streaming = context.streaming ?? false;
  const custom = context.renderFence?.(node, streaming);
  if (custom !== undefined) return <Fragment key={key}>{custom}</Fragment>;
  const fence: FenceRender | null =
    context.chatBlocks === false ? null : resolveFence(node, context.source, streaming);
  if (fence?.type === "card") return <ChatBlockView key={key} block={fence.block} />;
  if (fence?.type === "skeleton") return <ChatBlockSkeleton key={key} />;
  if (fence?.type === "document") {
    return (
      <ChatDocumentBlock
        key={key}
        document={fence.document}
        onSave={context.onSaveDocument}
        highlight={context.highlight}
      />
    );
  }
  const { language, text } = codeOf(node);
  // An empty fence (a stray closing fence while streaming) is not a block.
  if (!text.trim()) return null;
  return (
    <div key={key} className="chat-md-code">
      <div className="chat-md-code-head">
        <span className="chat-md-code-lang">{language || t("Code")}</span>
        <ChatCopyButton text={text} label={t("Copy code")} />
      </div>
      <pre>
        <code>
          {context.highlight ? (
            highlightText(text, context.highlight, key)
          ) : (
            <HighlightedCode code={text} language={language} />
          )}
        </code>
      </pre>
    </div>
  );
}

function renderTable(node: Table, context: Context, key: string): ReactNode {
  const [head, ...body] = node.children;
  const align = node.align ?? [];
  // GFM: every row has the header's width, short rows padded with empty
  // cells and extra cells dropped, so a column never shifts.
  const width = head?.children.length ?? 0;
  const cells = (row: Table["children"][number], tag: "th" | "td", rowKey: string) =>
    Array.from({ length: width }, (_, index) => {
      const slot = `${rowKey}.${index}`;
      const cell = row.children[index];
      const content = cell ? renderPhrasing(cell.children, context, slot) : null;
      const side = align[index] ?? undefined;
      return tag === "th" ? (
        <th key={slot} scope="col" data-align={side}>
          {content}
        </th>
      ) : (
        <td key={slot} data-align={side}>
          {content}
        </td>
      );
    });
  return (
    // A wide table scrolls inside its own frame; the region is reachable by
    // keyboard so it can be scrolled without a pointer.
    // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrollable region must take focus to scroll by keyboard
    <section key={key} className="chat-md-table" aria-label={t("Table")} tabIndex={0}>
      <table>
        {head ? (
          <thead>
            <tr>{cells(head, "th", `${key}.h`)}</tr>
          </thead>
        ) : null}
        <tbody>
          {body.map((row, index) => {
            const slot = `${key}.${index}`;
            return <tr key={slot}>{cells(row, "td", slot)}</tr>;
          })}
        </tbody>
      </table>
    </section>
  );
}

function renderPhrasing(nodes: Phrasing[], context: Context, key: string): ReactNode[] {
  return nodes.map((node, index) => renderInline(node, context, `${key}.${index}`));
}

function renderInline(node: Phrasing, context: Context, key: string): ReactNode {
  switch (node.type) {
    case "text":
      return <Fragment key={key}>{prose(node.value, context, key)}</Fragment>;
    case "inlineCode": {
      const content = mark(node.value, context, key);
      if (isFilePath(node.value)) {
        const custom = context.renderPath?.(node.value.trim());
        if (custom !== undefined) return <Fragment key={key}>{custom}</Fragment>;
        return (
          <code key={key} className="chat-md-path" data-path={node.value.trim()}>
            {content}
          </code>
        );
      }
      return <code key={key}>{content}</code>;
    }
    case "html":
      // `<br>` is the one tag replies lean on (a line break in a table cell).
      if (/^<br\s*\/?>$/i.test(node.value.trim())) return <br key={key} />;
      return <Fragment key={key}>{mark(node.value, context, key)}</Fragment>;
    case "break":
      return <br key={key} />;
    case "emphasis":
      return <em key={key}>{renderPhrasing(node.children, context, key)}</em>;
    case "strong":
      return <strong key={key}>{renderPhrasing(node.children, context, key)}</strong>;
    case "delete":
      return <del key={key}>{renderPhrasing(node.children, context, key)}</del>;
    case "link":
      return link(node.url, renderPhrasing(node.children, context, key), key);
    case "linkReference": {
      const definition = context.definitions.get(node.identifier);
      const label = renderPhrasing(node.children, context, key);
      return definition ? link(definition.url, label, key) : <Fragment key={key}>{label}</Fragment>;
    }
    case "image":
      return picture(node.url, node.alt ?? "", key);
    case "imageReference": {
      const definition = context.definitions.get(node.identifier);
      return definition ? (
        picture(definition.url, node.alt ?? "", key)
      ) : (
        <Fragment key={key}>{node.alt ?? ""}</Fragment>
      );
    }
    case "footnoteReference": {
      const index = context.footnotes.findIndex((note) => note.identifier === node.identifier);
      const label = index >= 0 ? String(index + 1) : (node.label ?? node.identifier);
      return (
        <sup key={key} className="chat-md-footnote-ref">
          <a href={`#${footnoteId(context.scope, node.identifier)}`}>{label}</a>
        </sup>
      );
    }
    default:
      return null;
  }
}

/** A link opens through the app's gate (the webview would otherwise navigate
 * itself away); an address the gate refuses stays its words, unlinked. */
function link(url: string, label: ReactNode, key: string): ReactNode {
  const href = safeExternalHref(url);
  if (!href) return <Fragment key={key}>{label}</Fragment>;
  return (
    <a
      key={key}
      href={href}
      target="_blank"
      rel="noreferrer"
      onClick={(event) => {
        event.preventDefault();
        void openExternalUrl(href);
      }}
    >
      {label}
    </a>
  );
}

/** A picture in a reply is never fetched (privacy, CSP): it is a link to
 * where it lives, under its description. */
function picture(url: string, alt: string, key: string): ReactNode {
  const words = alt.trim() || url;
  return link(url, <span className="chat-md-picture">{words}</span>, key);
}

/** Prose: the contraction repair, the paths marked, the search lit. */
function prose(value: string, context: Context, key: string): ReactNode[] {
  const text = context.repairProse ? repairContractionSpacing(value) : value;
  return splitPaths(text).map((piece, index) => {
    const slot = `${key}.${index}`;
    if (piece.kind === "text") {
      return <Fragment key={slot}>{mark(piece.text, context, slot)}</Fragment>;
    }
    const custom = context.renderPath?.(piece.text);
    if (custom !== undefined) return <Fragment key={slot}>{custom}</Fragment>;
    return (
      <span key={slot} className="chat-md-path" data-path={piece.text}>
        {mark(piece.text, context, slot)}
      </span>
    );
  });
}

function mark(value: string, context: Context, key: string): ReactNode[] {
  return highlightText(value, context.highlight, key);
}

/** A document the reply hands over: shown as a page, with Copy, and Save
 * note where the surface can save one. */
export function ChatDocumentBlock({
  document,
  onSave,
  highlight,
}: {
  document: ChatDocument;
  onSave?: (document: ChatDocument) => void;
  highlight?: string;
}) {
  const title = document.title || t("Document");
  return (
    <article className="chat-md-document" aria-label={title}>
      <header className="chat-md-document-head">
        <IconPageText size={16} aria-hidden="true" />
        <span className="chat-md-document-title">{title}</span>
        <span className="chat-md-document-actions">
          <ChatCopyButton text={document.text} label={t("Copy document")} />
          {onSave ? (
            <button type="button" className="chat-md-action" onClick={() => onSave(document)}>
              {t("Save note")}
            </button>
          ) : null}
        </span>
      </header>
      <div className="chat-md-document-page">
        <ChatMarkdown markdown={document.text} chatBlocks={false} highlight={highlight} />
      </div>
    </article>
  );
}
