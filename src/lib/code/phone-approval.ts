/**
 * An approval answered from the phone (lot C6.2, ADR-0130 addendum). When
 * the phone's signed decision is applied, the runtime's plugin tells the
 * desk's card with an `approval.response` frame of its own, carrying the
 * request's id and `answered_on: "phone"`. The card then shows the answer
 * and the "Needs you" row goes, so no stale card can answer the session's
 * next approval. The frame is known, not an unsupported one.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { HermesGatewayEvent } from "../hermes-gateway";
import { STEER_EVENT_TYPE } from "../hermes-session-steer";
import { t } from "../i18n";

/** The request a frame says the phone answered, or null for any other frame. */
export function requestAnsweredOnPhone(event: { type: string; payload?: unknown }): string | null {
  if (event.type !== "approval.response") return null;
  const payload = event.payload as Record<string, unknown> | undefined;
  if (payload?.answered_on !== "phone") return null;
  const id = payload.request_id;
  return typeof id === "string" && id.length > 0 ? id : null;
}

/** The requests this window heard the phone answer, newest last, bounded. */
const answeredOnPhone: string[] = [];
const ANSWERED_KEPT = 200;

/** Remembers that the phone answered this request. */
export function rememberAnsweredOnPhone(requestId: string): void {
  if (answeredOnPhone.includes(requestId)) return;
  answeredOnPhone.push(requestId);
  if (answeredOnPhone.length > ANSWERED_KEPT) answeredOnPhone.shift();
}

/**
 * Whether the phone already answered this request. The desk's reply would
 * reach the runtime as "the oldest approval waiting", which is then another
 * call's: a card the phone answered is never answered again from here.
 */
export function wasAnsweredOnPhone(requestId: string): boolean {
  return answeredOnPhone.includes(requestId);
}

// --- Lot C6.3: what the desk shows of the phone --------------------------

/** The event the desk hears when a turn from the phone is to be handed to a
 * run (`code::phone::desk::TURN_EVENT`). */
export const PHONE_TURN_EVENT = "subrosa://code-phone-turn";

/** A turn from the phone, as the desk announces it. */
export type PhoneTurnOffer = {
  turnId: string;
  runId: string;
  /** The run's stored sessions in this process. */
  sessions: string[];
  /** What the run is handed, its marker first. */
  text: string;
  /** What the person said, for the chat's own line. */
  shown: string;
};

/** Reads an announced turn, or null for anything else. */
export function phoneTurnOffer(payload: unknown): PhoneTurnOffer | null {
  if (!payload || typeof payload !== "object") return null;
  const p = payload as Record<string, unknown>;
  if (
    typeof p.turnId !== "string" ||
    typeof p.runId !== "string" ||
    typeof p.text !== "string" ||
    typeof p.shown !== "string" ||
    !Array.isArray(p.sessions) ||
    !p.sessions.every((s) => typeof s === "string")
  ) {
    return null;
  }
  return {
    turnId: p.turnId,
    runId: p.runId,
    sessions: p.sessions as string[],
    text: p.text,
    shown: p.shown,
  };
}

/** Listens to the turns from the phone; returns the cleanup. */
export function listenPhoneTurns(onOffer: (offer: PhoneTurnOffer) => void): () => void {
  let disposed = false;
  const subscription = Promise.resolve(
    listen(PHONE_TURN_EVENT, (event) => {
      const offer = phoneTurnOffer(event.payload);
      if (offer && !disposed) onOffer(offer);
    }),
  ).catch(() => () => {});
  return () => {
    disposed = true;
    void subscription.then((unlisten) => unlisten?.());
  };
}

/** Takes the turn for this window: true only for the one side that hands it
 * to the run (the desk's own process takes it after a grace otherwise). */
export function claimPhoneTurn(turnId: string): Promise<boolean> {
  return invoke<boolean>("code_phone_turn_claim", { turnId }).catch(() => false);
}

/** Says how this window's hand-over of a turn it took went: the hold the
 * desk began falls when it failed, and the phone is told either way. */
export function reportPhoneTurn(turnId: string, delivered: boolean): Promise<void> {
  return invoke<void>("code_phone_turn_report", { turnId, delivered }).catch(() => {});
}

/** The chat's line for something that came from the phone: a quiet system
 * beat, labeled so the desk never takes it for its own. */
export function phoneMarkEvent(sessionId: string, text: string): HermesGatewayEvent {
  return {
    type: STEER_EVENT_TYPE,
    session_id: sessionId,
    payload: { text, label: t("From your phone") },
  };
}

/** What the desk's chat says of an approval the phone answered. */
export function answeredOnPhoneText(choice: unknown): string {
  return choice === "once" ? t("Approved on your phone.") : t("Refused on your phone.");
}
