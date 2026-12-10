import { t } from "../../lib/i18n";
import { IconArrowUpRight } from "central-icons/IconArrowUpRight";
import { IconGlobe } from "central-icons/IconGlobe";
import { IconNoteText } from "central-icons/IconNoteText";
import type { ChatBlock, LinksChatBlock, NotesChatBlock } from "../../lib/chat-blocks";
import { requestOpenNoteFromChat } from "../../lib/chat-blocks-nav";
import { openExternalUrl } from "../../lib/tauri";
import { PlacesCard } from "./PlacesCard";
import { ProposalCard } from "./ProposalCard";
import { AssistantMediaCard } from "./AssistantMediaCard";
import { ChartCard } from "./ChartCard";
import { TableCard } from "./TableCard";
import { CanvasCard } from "./CanvasCard";
import { SaveToggle } from "../chat/LibraryActions";
import { linkSaveRequest } from "../../lib/chat-library";
import { TryOnCard } from "./TryOnCard";
import { QuizCard } from "./QuizCard";
import { FlashcardsCard } from "./FlashcardsCard";
import { FileCard } from "./FileCard";
import { ConnectorAppCard } from "./ConnectorAppCard";
import { ConnectorCallCard } from "./ConnectorCallCard";
import "../../styles/chat-sources.css";

/**
 * Renders one parsed chat block (see src/lib/chat-blocks.ts). Shared by the
 * desktop markdown renderer and mobile SimpleMarkdown, so it styles itself
 * with tokens only and owns no layout assumptions beyond "inline in a reply".
 */
export function ChatBlockView({ block }: { block: ChatBlock }) {
  switch (block.kind) {
    case "media":
      return <AssistantMediaCard key={block.proposalId} id={block.proposalId} />;
    case "links":
      return <LinkPreviewCard block={block} />;
    case "places":
      return <PlacesCard block={block} />;
    case "notes":
      return <NotesCard block={block} />;
    case "proposal":
      return <ProposalCard block={block} />;
    case "chart":
      return <ChartCard block={block} />;
    case "table":
      return <TableCard block={block} />;
    case "canvas":
      return <CanvasCard block={block} />;
    case "tryon":
      return <TryOnCard block={block} />;
    case "quiz":
      return <QuizCard block={block} />;
    case "flashcards":
      return <FlashcardsCard block={block} />;
    case "file":
      return <FileCard block={block} />;
    case "connector":
      return <ConnectorCallCard key={block.callId} block={block} />;
    case "app":
      return <ConnectorAppCard key={block.appId} block={block} />;
    default:
      return null;
  }
}

/** The user's own notes, cited as rows that open the note in the app. */
function NotesCard({ block }: { block: NotesChatBlock }) {
  return (
    <section className="chat-block" aria-label={block.title || t("From your notes")}>
      {block.title ? <h4 className="chat-block-title">{block.title}</h4> : null}
      <ul className="chat-block-rows">
        {block.notes.map((note) => (
          <li key={note.id}>
            <button
              type="button"
              className="chat-block-row"
              title={t("Open {name}", { name: note.title })}
              onClick={() => requestOpenNoteFromChat(note.id)}
            >
              <span className="chat-block-row-icon" aria-hidden>
                <IconNoteText size={16} />
              </span>
              <span className="chat-block-row-body">
                <span className="chat-block-row-title">{note.title}</span>
                {note.snippet ? <span className="chat-block-row-meta">{note.snippet}</span> : null}
              </span>
              <span className="chat-block-row-open" aria-hidden>
                <IconArrowUpRight size={14} />
              </span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

/**
 * Placeholder while a block's fence is still streaming in: the card's shape
 * with pulsing bars, so the reply never flashes half-written JSON. Bars rest
 * under prefers-reduced-motion (see app.css).
 */
export function ChatBlockSkeleton() {
  return (
    <div className="chat-block chat-block-skeleton" aria-hidden>
      <span className="chat-block-skeleton-bar" style={{ width: "38%" }} />
      <span className="chat-block-skeleton-bar" style={{ width: "86%" }} />
      <span className="chat-block-skeleton-bar" style={{ width: "72%" }} />
    </div>
  );
}

/** Sources as chips (plan Finition, D2): a reply cites several, and a row
 * per source pushed the answer down. Each chip is its title and its site;
 * the snippet and the date live in its tooltip, the address opens on press. */
function LinkPreviewCard({ block }: { block: LinksChatBlock }) {
  return (
    <section className="chat-block chat-sources" aria-label={block.title || t("Sources")}>
      {block.title ? <h4 className="chat-block-title">{block.title}</h4> : null}
      <ul className="chat-sources-list">
        {block.links.map((link) => (
          <li key={link.url} className="chat-source">
            <button
              type="button"
              className="chat-source-open"
              onClick={() => void openExternalUrl(link.url)}
              title={[link.snippet, link.publishedAt, link.url].filter(Boolean).join("\n")}
            >
              <span className="chat-source-icon" aria-hidden>
                <IconGlobe size={14} />
              </span>
              <span className="chat-source-title">{link.title}</span>
              {link.domain ? <span className="chat-source-domain">{link.domain}</span> : null}
            </button>
            <SaveToggle
              request={linkSaveRequest(link)}
              className="chat-block-save chat-source-save"
            />
          </li>
        ))}
      </ul>
    </section>
  );
}
