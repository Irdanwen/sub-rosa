// biome-ignore-all lint/suspicious/noArrayIndexKey: a verbatim copy of the former renderer, kept as it was
// A frozen copy of the desktop chat's former markdown renderer, for the D2
// comparison only (src/test/chat-markdown.test.tsx): `renderMarkdownBlocks`
// and `renderInlineMarkdown` as they stand in AgentWorkspace.tsx at
// origin/main 38eff46c9, lines 12089 to 12355, unchanged but for the
// imports. Delete it together with the old renderer (ADR-0179).
import type { ReactNode } from "react";
import { ChatBlockSkeleton, ChatBlockView } from "../../components/chat-blocks/ChatBlockView";
import { HighlightedCode } from "../../components/chat/HighlightedCode";
import { repairContractionSpacing } from "../../lib/agent-chat-runtime";
import { resolveChatBlockFence } from "../../lib/chat-blocks";
import { safeExternalHref } from "../../lib/external-link";
import { highlightText } from "../../lib/highlight-text";
import { openExternalUrl } from "../../lib/tauri";

/** The former `MarkdownContent`, without its memo. */
export function LegacyDesktopMarkdown({ markdown }: { markdown: string }) {
  return <div className="agent-markdown">{renderMarkdownBlocks(markdown)}</div>;
}

function renderMarkdownBlocks(
  markdown: string,
  highlight?: string,
  repairProse = false,
  streaming = false,
) {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  const blocks: ReactNode[] = [];
  let paragraph: string[] = [];
  let key = 0;

  const flushParagraph = () => {
    const text = paragraph.join("\n").trim();
    paragraph = [];
    if (!text) return;
    blocks.push(
      <p key={`p-${key++}`}>{renderInlineMarkdown(text, key, highlight, repairProse)}</p>,
    );
  };

  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index];
    const trimmed = line.trim();
    if (!trimmed) {
      flushParagraph();
      continue;
    }

    if (trimmed.startsWith("```")) {
      flushParagraph();
      const info = trimmed.slice(3).trim();
      const code: string[] = [];
      index += 1;
      while (index < lines.length && !lines[index].trim().startsWith("```")) {
        code.push(lines[index]);
        index += 1;
      }
      const terminated = index < lines.length;
      const body = code.join("\n");
      // Chat blocks (ADR-0024): a `subrosa:*` fence renders as a card when
      // its payload validates, as a skeleton while it is still streaming in,
      // and degrades to the plain code block below otherwise.
      const chatBlock = resolveChatBlockFence(info, body, terminated, streaming);
      if (chatBlock?.type === "card") {
        blocks.push(<ChatBlockView key={`block-${key++}`} block={chatBlock.block} />);
        continue;
      }
      if (chatBlock?.type === "skeleton") {
        blocks.push(<ChatBlockSkeleton key={`block-${key++}`} />);
        continue;
      }
      // Skip empty fences — including a stray trailing ``` while streaming —
      // so we don't flash an empty code block (a bare padded gray bar).
      if (body.trim()) {
        blocks.push(
          <pre key={`code-${key++}`}>
            <code>
              {highlight ? (
                highlightText(body, highlight, `code-${key}`)
              ) : (
                <HighlightedCode code={body} language={info} />
              )}
            </code>
          </pre>,
        );
      }
      continue;
    }

    // Thematic break (---, ***, ___) → a quiet rule instead of literal dashes.
    if (/^([-*_])\1{2,}$/.test(trimmed)) {
      flushParagraph();
      blocks.push(<hr key={`hr-${key++}`} className="agent-md-rule" />);
      continue;
    }

    // Blockquote: strip the > prefix and re-render the inner lines, so quotes
    // can hold paragraphs, lists, or code like any other block.
    if (trimmed.startsWith(">")) {
      flushParagraph();
      const quoted: string[] = [];
      while (index < lines.length && lines[index].trim().startsWith(">")) {
        quoted.push(lines[index].trim().replace(/^>\s?/, ""));
        index += 1;
      }
      index -= 1;
      blocks.push(
        <blockquote key={`quote-${key++}`}>
          {renderMarkdownBlocks(quoted.join("\n"), highlight, repairProse, streaming)}
        </blockquote>,
      );
      continue;
    }

    // Pipe table: a |…| row followed by a |---|---| separator.
    const isTableRow = (value: string) =>
      value.startsWith("|") && value.endsWith("|") && value.length > 1;
    if (
      isTableRow(trimmed) &&
      index + 1 < lines.length &&
      /^\|(\s*:?-+:?\s*\|)+$/.test(lines[index + 1].trim())
    ) {
      flushParagraph();
      const splitRow = (value: string) =>
        value
          .slice(1, -1)
          .split("|")
          .map((cell) => cell.trim());
      const header = splitRow(trimmed);
      index += 2;
      const rows: string[][] = [];
      while (index < lines.length && isTableRow(lines[index].trim())) {
        rows.push(splitRow(lines[index].trim()));
        index += 1;
      }
      index -= 1;
      blocks.push(
        <div key={`table-${key++}`} className="agent-md-table">
          <table>
            <thead>
              <tr>
                {header.map((cell, cellIndex) => (
                  <th key={cellIndex}>{renderInlineMarkdown(cell, key, highlight, repairProse)}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((row, rowIndex) => (
                <tr key={rowIndex}>
                  {row.map((cell, cellIndex) => (
                    <td key={cellIndex}>
                      {renderInlineMarkdown(cell, key, highlight, repairProse)}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>,
      );
      continue;
    }

    const heading = /^(#{1,4})\s+(.+)$/.exec(trimmed);
    if (heading) {
      flushParagraph();
      const level = Math.min(heading[1].length, 3);
      const content = renderInlineMarkdown(heading[2], key, highlight, repairProse);
      blocks.push(
        level === 1 ? <h2 key={`h-${key++}`}>{content}</h2> : <h3 key={`h-${key++}`}>{content}</h3>,
      );
      continue;
    }

    const unordered = /^[-*]\s+(.+)$/.exec(trimmed);
    const ordered = /^\d+\.\s+(.+)$/.exec(trimmed);
    if (unordered || ordered) {
      flushParagraph();
      const orderedList = Boolean(ordered);
      const items: string[] = [];
      while (index < lines.length) {
        const candidate = lines[index].trim();
        const match = orderedList
          ? /^\d+\.\s+(.+)$/.exec(candidate)
          : /^[-*]\s+(.+)$/.exec(candidate);
        if (!match) break;
        items.push(match[1]);
        index += 1;
      }
      index -= 1;
      const listItems = items.map((item, itemIndex) => (
        <li key={`li-${key}-${itemIndex}`}>
          {renderInlineMarkdown(item, key + itemIndex, highlight, repairProse)}
        </li>
      ));
      blocks.push(
        orderedList ? (
          <ol key={`list-${key++}`}>{listItems}</ol>
        ) : (
          <ul key={`list-${key++}`}>{listItems}</ul>
        ),
      );
      continue;
    }

    paragraph.push(line);
  }

  flushParagraph();
  return blocks;
}

/** Exported for the shared link-safety corpus, which asserts that this renderer
 * and `SimpleMarkdown` agree on which hrefs may become anchors. */
export function renderInlineMarkdown(
  text: string,
  keySeed: number,
  highlight?: string,
  repairProse = false,
): ReactNode[] {
  const nodes: ReactNode[] = [];
  const mark = (value: string, slot: string) =>
    highlightText(value, highlight, `${keySeed}-${slot}`);
  // Prose runs (plain text, emphasis, link text) get the contraction-spacing
  // repair; code spans and URLs go through `mark` untouched.
  const markProse = (value: string, slot: string) =>
    mark(repairProse ? repairContractionSpacing(value) : value, slot);
  // `i` so `HTTPS://…` is recognized as a link and gated, rather than slipping
  // past the pattern and rendering as raw text (SimpleMarkdown matches any
  // scheme and defers to the gate, so the two engines must agree here).
  const pattern =
    /(\*\*([^*]+)\*\*|\*([^*]+)\*|~~([^~]+)~~|`([^`]+)`|\[([^\]]+)\]\(\s*(https?:\/\/[^)\s]+)\s*\))/gi;
  let lastIndex = 0;
  let index = 0;
  let match = pattern.exec(text);
  while (match !== null) {
    if (match.index > lastIndex) {
      nodes.push(...markProse(text.slice(lastIndex, match.index), `g${index}`));
    }
    if (match[2]) {
      nodes.push(
        <strong key={`strong-${keySeed}-${index}`}>{markProse(match[2], `s${index}`)}</strong>,
      );
    } else if (match[3]) {
      nodes.push(<em key={`em-${keySeed}-${index}`}>{markProse(match[3], `e${index}`)}</em>);
    } else if (match[4]) {
      nodes.push(<del key={`del-${keySeed}-${index}`}>{markProse(match[4], `d${index}`)}</del>);
    } else if (match[5]) {
      nodes.push(<code key={`code-${keySeed}-${index}`}>{mark(match[5], `c${index}`)}</code>);
    } else if (match[6] && match[7]) {
      // The webview drops target="_blank", so a click routes through the Rust
      // open command (see open_url.rs). The pattern above also matches http,
      // which the app cannot open: such a link would navigate the app's own
      // webview away, so an href that does not pass `safeExternalUrl` stays
      // literal text. `match` is reassigned by the loop, so the closure must
      // capture the href by value.
      const href = safeExternalHref(match[7]);
      if (href) {
        nodes.push(
          ((target: string, label: string) => (
            <a
              key={`link-${keySeed}-${index}`}
              href={target}
              rel="noreferrer"
              target="_blank"
              onClick={(event) => {
                event.preventDefault();
                void openExternalUrl(target);
              }}
            >
              {markProse(label, `a${index}`)}
            </a>
          ))(href, match[6]),
        );
      } else {
        nodes.push(...markProse(match[0], `g${index}`));
      }
    }
    lastIndex = pattern.lastIndex;
    index += 1;
    match = pattern.exec(text);
  }
  if (lastIndex < text.length) {
    nodes.push(...markProse(text.slice(lastIndex), "t"));
  }
  return nodes;
}
