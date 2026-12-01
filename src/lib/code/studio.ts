/**
 * The Studio at the service of a code run (lot C8.9, ADR-0148): the cards a
 * run's Studio requests wait on, each with its price, and the person's
 * answer. Rust decides and spends (`src-tauri/src/code/studio/`); the window
 * reads the cards on mount and on the event, and sends the click. Nothing
 * here polls.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useState } from "react";

/** The event a run's Studio cards change on (`EVENT` in Rust). */
export const CODE_STUDIO_EVENT = "subrosa://code-studio";

/** A Studio request that waits for the person (`Card` in Rust). */
export type StudioCard = {
  id: string;
  sessionId: string;
  /** `ios_app_icon` or `image`. */
  asset: string;
  width: number | null;
  height: number | null;
  model: string;
  priceUsd: number;
  /** Where the files go, relative to the working folder. */
  path: string;
  files: string[];
  /** The agent's words: shown framed, as words the person did not write. */
  prompt: string;
  source: string | null;
  /** The model's pictures carry the operator's watermark (its catalog says
   * so): said before the person pays. */
  watermarked: boolean;
  /** The watermark was seen on this kind of model; else it is read from the
   * operator's catalog alone. */
  watermarkMeasured: boolean;
  /** The files that exist now where this writes: Generate replaces them. */
  replaces: string[];
  /** The picture was paid for already (this much, counted in the run):
   * Generate writes it and charges nothing more. */
  keptUsd: number | null;
  sandboxed: boolean;
};

/** How a request the person said yes to ended (`OutcomeKind` in Rust). */
export type StudioOutcomeKind =
  | "made"
  | "refused"
  | "unconfirmed"
  | "changed"
  | "blocked"
  | "failed";

/** The end of a request, for the window once its card is gone (`Outcome`). */
export type StudioOutcome = {
  id: string;
  sessionId: string;
  kind: StudioOutcomeKind;
  model: string;
  path: string;
  count: number;
  costUsd: number;
  replaces: string[];
  /** The operator stated a cost far above the quote: the quote was counted. */
  overstated: boolean;
};

export type StudioSnapshot = { cards: StudioCard[]; outcomes: StudioOutcome[] };

type StudioNotice = { sessionId: string } & Partial<StudioSnapshot>;

export function codeStudioRequests(sessionId: string): Promise<StudioSnapshot> {
  return invoke<StudioSnapshot>("code_studio_requests", { request: { sessionId } });
}

/** The person's click: Generate (`true`) or Decline. */
export function answerCodeStudio(id: string, generate: boolean): Promise<void> {
  return invoke<void>("code_studio_answer", { request: { id, generate } });
}

/** A chat's waiting Studio cards and latest outcomes, kept current from
 * Rust's news. */
export function useStudioCards(sessionId: string | null | undefined) {
  const [cards, setCards] = useState<StudioCard[]>([]);
  const [outcomes, setOutcomes] = useState<StudioOutcome[]>([]);
  const refresh = useCallback(() => {
    if (!sessionId) {
      setCards([]);
      setOutcomes([]);
      return;
    }
    void codeStudioRequests(sessionId)
      .then((snapshot) => {
        setCards(snapshot.cards ?? []);
        setOutcomes(snapshot.outcomes ?? []);
      })
      .catch(() => {
        setCards([]);
        setOutcomes([]);
      });
  }, [sessionId]);

  useEffect(() => {
    refresh();
    if (!sessionId) return;
    let unlisten: (() => void) | undefined;
    let stopped = false;
    void listen<StudioNotice>(CODE_STUDIO_EVENT, (event) => {
      if (event.payload.sessionId !== sessionId) return;
      setCards(event.payload.cards ?? []);
      setOutcomes(event.payload.outcomes ?? []);
    })
      .then((stop) => {
        if (stopped) stop();
        else unlisten = stop;
      })
      .catch(() => {
        // No event bridge (a browser preview): the cards read on mount alone.
      });
    return () => {
      stopped = true;
      unlisten?.();
    };
  }, [refresh, sessionId]);

  return { cards, outcomes, refresh };
}
