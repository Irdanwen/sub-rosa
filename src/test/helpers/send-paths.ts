// Every way this app sends a prompt (helpers of the send path itself), and
// what Hermes 0.19 stores from it (hermes-019-prompts.ts). Shared by the
// test of `promptWords` and by the replays that check no send path draws a
// turn twice.
import { promptWithAttachments } from "../../lib/agent-attachment-prompt";
import { type ComposerMention, promptWithMentions } from "../../lib/agent-mentions";
import { categoryPrompt } from "../../lib/issue-report-prompt";
import { explicitSkillInvocationPrompt } from "../../lib/skill-slash-commands";
import {
  hermesStoredWithImages,
  hermesStoredWithNativeImages,
  hermesStoredWithReferences,
} from "./hermes-019-prompts";

export type Send = {
  typed: string;
  attachments: { name: string; rootLabel: string; path: string; textPath?: string }[];
  mentions: ComposerMention[];
  skill: boolean;
  report: boolean;
  unsupportedImage: boolean;
  references: "expanded" | "warned" | "blocked";
  images: { path: string; description?: string }[];
  /** Images a model that sees reads (native mode, the mode this app sets). */
  nativeImages: { path?: string; url?: string }[];
  /** A trusted folder's own command in Code mode (`projectCommandSubmission`):
   * the template it expands to, submitted with the same blocks as what was
   * typed. */
  command?: string;
};

/** What the ledger keeps as the turn's words (`displayContent`), and what
 * Hermes stores from what the app submitted (`runtimeContent`). */
export function sendAndStore(send: Send) {
  const decorate = (text: string) =>
    promptWithMentions(promptWithAttachments(text, send.attachments), send.mentions);
  const display = decorate(send.typed);
  const typed = send.command === undefined ? display : decorate(send.command);
  let runtime = send.skill
    ? explicitSkillInvocationPrompt(
        [
          {
            name: "relire",
            relativePath: "relire/SKILL.md",
            content: "Relis le texte.\n\nPuis corrige.",
          },
        ],
        typed,
      )
    : typed;
  if (send.report) runtime = categoryPrompt("bug", runtime);
  // AgentWorkspace's `unsupportedImageInputPrompt`: an app-written context block.
  if (send.unsupportedImage) {
    runtime = `${runtime}\n\n--- Attached Context ---\nThe selected model does not support image input in Sub Rosa.`;
  }
  const stored = hermesStoredWithNativeImages(
    hermesStoredWithImages(hermesStoredWithReferences(runtime, send.references), send.images),
    send.nativeImages,
  );
  return { display, submitted: runtime, stored };
}

export const none: Send = {
  typed: "Résume la note.",
  attachments: [],
  mentions: [],
  skill: false,
  report: false,
  unsupportedImage: false,
  references: "expanded",
  images: [],
  nativeImages: [],
};
export const note: ComposerMention = { kind: "note", label: "Réunion du lundi", noteId: "n-1" };
export const file: ComposerMention = { kind: "file", label: "plan.md", path: "/Users/x/plan.md" };
export const folder: ComposerMention = { kind: "folder", label: "src", path: "/Users/x/src" };
export const image: ComposerMention = {
  kind: "file",
  label: "capture.png",
  path: "/Users/x/capture.png",
};
export const attachment = {
  name: "note.md",
  rootLabel: "Documents",
  path: "/Users/x/Documents/note.md",
};
export const capture = {
  name: "capture.png",
  rootLabel: "Bureau",
  path: "/Users/x/Desktop/capture.png",
};

const REVIEW =
  "Relis le code du dossier src et liste les défauts, du plus grave au moins grave.\n\n@src/main.ts";

export const sendPaths: [string, Partial<Send>][] = [
  ["plain text", {}],
  ["an attachment", { attachments: [attachment] }],
  [
    "an attachment with its extracted text",
    { attachments: [{ ...attachment, textPath: "/Users/x/note.txt" }] },
  ],
  ["empty text with an attachment", { typed: "", attachments: [attachment] }],
  ["a note mention", { mentions: [note] }],
  ["file and folder mentions", { mentions: [file, folder] }],
  ["an image mention", { mentions: [image] }],
  ["empty text with a mention", { typed: "", mentions: [note] }],
  ["an attachment and a mention", { attachments: [attachment], mentions: [note] }],
  [
    "an image Hermes describes",
    {
      mentions: [image],
      images: [{ path: "/Users/x/capture.png", description: "Un tableau [3 lignes]." }],
    },
  ],
  ["an image Hermes failed to read", { images: [{ path: "/Users/x/capture.png" }] }],
  [
    "empty text with an image",
    { typed: "", mentions: [image], images: [{ path: "/Users/x/capture.png" }] },
  ],
  [
    "an image a model sees (native)",
    { attachments: [capture], nativeImages: [{ path: capture.path }] },
  ],
  [
    "a mentioned image a model sees (native)",
    {
      typed: "Décris @capture.png.",
      mentions: [image],
      nativeImages: [{ path: "/Users/x/capture.png" }],
    },
  ],
  [
    "a pasted image alone, a model sees (native)",
    { typed: "", attachments: [capture], nativeImages: [{ path: capture.path }] },
  ],
  [
    "two images and a link a model sees (native)",
    {
      attachments: [capture, { ...capture, name: "plan.png", path: "/Users/x/Desktop/plan.png" }],
      nativeImages: [
        { path: capture.path },
        { path: "/Users/x/Desktop/plan.png" },
        { url: "https://exemple.fr/a.png" },
      ],
    },
  ],
  [
    "an image a model sees, with a reference",
    { typed: "Compare @diff.", attachments: [capture], nativeImages: [{ path: capture.path }] },
  ],
  ["a folder's command", { typed: "/review src", command: REVIEW }],
  [
    "a folder's command with arguments",
    { typed: "/deploy target=prod now", command: "Déploie sur prod, maintenant, après les tests." },
  ],
  [
    "a folder's command with an attachment",
    { typed: "/review src", command: REVIEW, attachments: [attachment] },
  ],
  [
    "a folder's command with a reference",
    { typed: "/explain @diff", command: "Explique ce diff : @diff" },
  ],
  ["@diff", { typed: "Compare @diff avec la note." }],
  ["@staged at the end", { typed: "Relis @staged" }],
  ["@url:", { typed: "Lis @url:https://exemple.fr/page, puis résume." }],
  ["@file: quoted with lines", { typed: "Ouvre @file:`notes du jour.md`:2-4 et corrige." }],
  ["@folder: and @git:", { typed: "Compare @folder:src et @git:3 !" }],
  ["a reference Hermes could not fetch", { typed: "Lis @url:https://x.fr", references: "warned" }],
  ["a reference Hermes refused (too large)", { typed: "Lis @folder:/", references: "blocked" }],
  ["a reference with a mention block", { typed: "Compare @diff.", mentions: [note] }],
  ["a reference with an attachment block", { typed: "Compare @diff.", attachments: [attachment] }],
  ["an e-mail, not a reference", { typed: "Écris à jean@exemple.fr." }],
  ["a skill command", { typed: "Relis ce texte.", skill: true }],
  [
    "a skill command with a mention and a reference",
    { typed: "Relis @diff.", skill: true, mentions: [note] },
  ],
  ["an issue report", { typed: "Le bouton ne répond pas.", report: true }],
  ["a model that cannot read images", { mentions: [image], unsupportedImage: true }],
  ["/goal (its goal text is the prompt)", { typed: "Finir le rapport mensuel." }],
  ["a slash command kept as text", { typed: "/tmp/notes ne s'ouvre pas" }],
];
