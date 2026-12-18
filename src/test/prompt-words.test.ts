import { describe, expect, it } from "vitest";
import { promptWords, visiblePromptText } from "../lib/agent-chat-runtime";
import {
  attachment,
  file,
  folder,
  image,
  none,
  note,
  type Send,
  sendAndStore,
  sendPaths,
} from "./helpers/send-paths";

// The words guard of the live turns compares the text this app sent with the
// prompt Hermes 0.19 stored from it, through `promptWords` on both sides.
// Every way the app sends a prompt, and every way Hermes rewrites what it
// stores, must leave the two equal; a turn's own prompt otherwise reads as
// another turn's, and the turn draws twice while it runs. A folder's command
// is told by what it submits (lib/sent-prompts.ts).

describe("promptWords: what the app sent and what Hermes 0.19 stored", () => {
  it.each(sendPaths)("%s", (_name, partial) => {
    const { display, submitted, stored } = sendAndStore({ ...none, ...partial });
    // What was submitted always reads as stored; what was shown too, but for
    // a folder's command, which shows what was typed and submits its template.
    expect(promptWords(submitted)).toBe(promptWords(stored));
    if (partial.command === undefined) expect(promptWords(display)).toBe(promptWords(stored));
    else expect(promptWords(display)).not.toBe(promptWords(stored));
    expect(promptWords(display)).not.toBe("");
  });

  it("holds over a thousand generated sends", () => {
    let state = 7;
    const rand = () => {
      state = (state * 1103515245 + 12345) % 2147483648;
      return state / 2147483648;
    };
    const pick = <T>(items: T[]) => items[Math.floor(rand() * items.length)] as T;
    const words = [
      "Résume",
      "la",
      "NOTE",
      "été",
      "ça",
      "ok,",
      "puis",
      "?",
      "!",
      "jean@exemple.fr",
      "@diff",
      "@staged,",
      "@url:https://x.fr/a?b=1",
      "@file:`a b.md`:1-3",
      "@folder:src",
      "@git:2",
      "a/@b",
      "@quelqu'un",
      "🚀",
      "\n",
      "  ",
    ];
    let checked = 0;
    for (let n = 0; n < 1000; n += 1) {
      const typed = Array.from({ length: Math.floor(rand() * 9) }, () => pick(words)).join(
        pick([" ", "  ", "\n", ""]),
      );
      const send: Send = {
        typed,
        attachments: rand() < 0.4 ? [attachment] : [],
        mentions: rand() < 0.4 ? [pick([note, file, folder, image])] : [],
        skill: rand() < 0.2,
        report: rand() < 0.15,
        unsupportedImage: rand() < 0.1,
        references: pick(["expanded", "warned", "blocked"] as const),
        images:
          rand() < 0.2
            ? [{ path: "/Users/x/i.png", description: rand() < 0.5 ? "Un chat." : undefined }]
            : [],
        nativeImages:
          rand() < 0.25
            ? Array.from({ length: 1 + Math.floor(rand() * 3) }, (_, i) =>
                rand() < 0.8 ? { path: `/Users/x/i${i}.png` } : { url: `https://x.fr/${i}.png` },
              )
            : [],
      };
      const { display, stored } = sendAndStore(send);
      // Words that come to nothing (references alone) never guard a place.
      if (!promptWords(display)) continue;
      checked += 1;
      expect(promptWords(stored), JSON.stringify(send)).toBe(promptWords(display));
    }
    expect(checked).toBeGreaterThan(800);
  });

  it("takes off only what one side carries, never the person's words", () => {
    // Punctuation is the person's.
    expect(promptWords("Résume la note")).not.toBe(promptWords("Résume la note."));
    // The attachment and mention blocks are stored as sent: two sends of the
    // same words with other files stay apart.
    const withFile = (name: string) =>
      sendAndStore({ ...none, attachments: [{ ...attachment, name, path: `/Users/x/${name}` }] });
    expect(promptWords(withFile("a.md").display)).not.toBe(promptWords(withFile("b.md").display));
    expect(promptWords(sendAndStore({ ...none, mentions: [note] }).display)).not.toBe(
      promptWords(sendAndStore({ ...none, mentions: [file] }).display),
    );
    // Hermes' native image hints are its own: a person who writes one keeps it.
    expect(promptWords("Lis ceci.\n\n[Image attached at: /x.png]\n[screenshot]")).toBe(
      promptWords("Lis ceci."),
    );
    expect(promptWords("Le texte [Image attached at: /x.png] au milieu")).toContain(
      "image attached",
    );
    // Without the image Hermes stores with it ("[screenshot]"), a line a
    // person writes at the end stays, in the words and in the bubble.
    const written = "Lis ceci.\n\n[Image attached at: /x.png]";
    expect(promptWords(written)).toContain("image attached");
    expect(visiblePromptText(written)).toContain("[Image attached at: /x.png]");
    expect(visiblePromptText(`${written}\n[screenshot]`)).toBe("Lis ceci.");
    // Two hints with one image are not Hermes' either.
    expect(visiblePromptText(`${written}\n[Image attached at: /y.png]\n[screenshot]`)).toContain(
      "/y.png",
    );
  });

  it("tells apart prompts that differ by more than accents, case or spacing", () => {
    expect(promptWords("[Objectif] Continue (1).")).not.toBe(
      promptWords("[Objectif] Continue (2)."),
    );
    expect(promptWords("Continue.")).not.toBe(promptWords("[Objectif] Continue."));
    expect(promptWords("Résume  la\nnote.")).toBe(promptWords("resume la note."));
  });
});
