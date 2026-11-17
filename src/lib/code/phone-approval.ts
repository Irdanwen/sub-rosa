/**
 * An approval answered from the phone (lot C6.2, ADR-0130 addendum). When
 * the phone's signed decision is applied, the runtime's plugin tells the
 * desk's card with an `approval.response` frame of its own, carrying the
 * request's id and `answered_on: "phone"`. The card then shows the answer
 * and the "Needs you" row goes, so no stale card can answer the session's
 * next approval. The frame is known, not an unsupported one.
 */

/** The request a frame says the phone answered, or null for any other frame. */
export function requestAnsweredOnPhone(event: { type: string; payload?: unknown }): string | null {
  if (event.type !== "approval.response") return null;
  const payload = event.payload as Record<string, unknown> | undefined;
  if (payload?.answered_on !== "phone") return null;
  const id = payload.request_id;
  return typeof id === "string" && id.length > 0 ? id : null;
}
