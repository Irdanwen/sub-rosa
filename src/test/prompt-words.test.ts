import { describe, expect, it } from "vitest";
import { promptWords } from "../lib/agent-chat-runtime";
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
// another turn's, and the turn draws twice while it runs.

describe("promptWords: what the app sent and what Hermes 0.19 stored", () => {
  it.each(sendPaths)("%s", (_name, partial) => {
    const { display, stored } = sendAndStore({ ...none, ...partial });
    expect(promptWords(display)).toBe(promptWords(stored));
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
      };
      const { display, stored } = sendAndStore(send);
      // Words that come to nothing (references alone) never guard a place.
      if (!promptWords(display)) continue;
      checked += 1;
      expect(promptWords(stored), JSON.stringify(send)).toBe(promptWords(display));
    }
    expect(checked).toBeGreaterThan(800);
  });

  it("tells apart prompts that differ by more than accents, case or spacing", () => {
    expect(promptWords("[Objectif] Continue (1).")).not.toBe(
      promptWords("[Objectif] Continue (2)."),
    );
    expect(promptWords("Continue.")).not.toBe(promptWords("[Objectif] Continue."));
    expect(promptWords("Résume  la\nnote.")).toBe(promptWords("resume la note."));
  });
});
