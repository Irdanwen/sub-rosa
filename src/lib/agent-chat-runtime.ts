import type {
  AgentMessageDto,
  AgentToolEventDto,
  AgentToolEventStatus,
  HermesSessionMessage,
} from "./tauri";
import type { HermesGatewayEvent } from "./hermes-gateway";
import {
  isContextOverflowErrorSentinel,
  isContextOverflowMessage,
  isInsufficientCreditsMessage,
  isUpstreamProviderFailureErrorSentinel,
  isUpstreamProviderFailureMessage,
  isUpstreamRateLimitedErrorSentinel,
  isUpstreamRateLimitedMessage,
} from "./errors";
import {
  isModelSwitchMarker,
  isScheduledRunPreamble,
  stripScheduledRunPreamble,
} from "./hermes-adapter";
import { stripMentionPromptBlock } from "./agent-mentions";
import { type HermesProcessNotice, parseHermesProcessNotice } from "./hermes-process-notice";
import { displayedUserMessageText } from "./issue-report-prompt";
import { displayedSkillInvocationText } from "./skill-slash-commands";
import { STEER_EVENT_TYPE, steeringPartLabel, steeringPartText } from "./hermes-session-steer";
import { parseHermesMode } from "./hermes-control-plane";
import {
  checkApprovalAllowsAlways,
  checkApprovalDescription,
  rememberCheckRule,
} from "./code/check-approval";
import {
  rememberRuleApproval,
  ruleApprovalAllowsAlways,
  ruleApprovalDescription,
} from "./code/rule-approval";
import { toolActivityLabel } from "./agent-tool-labels";
import {
  appendStreamedText,
  completeAssistantTextPart,
  completeStepText,
  isSubagentPart,
} from "./live-text-parts";
import { createLiveTurnOverlap } from "./live-turn-overlap";
import type { ToolCallSource } from "./code/tool-rows";

export type LiveHermesEvent = HermesGatewayEvent & {
  receivedAt: string;
  /** The turn the frame belongs to, `E:n` (live-turn-ledger.ts); none for a
   * frame of no turn (a subagent's report, `session.info`, a local frame). */
  turn?: string;
  /** The connection epoch it arrived on, and its place in the protocol. */
  epoch?: number;
  seq?: number;
  /** The prompt row its turn runs, once known, and the words this app sent. */
  prompt?: string;
  promptText?: string;
};

export type AgentChatTextPart = {
  type: "text";
  text: string;
  status?: "running" | "complete";
};

export type AgentChatReasoningPart = {
  type: "reasoning";
  text: string;
  status: "running" | "complete";
};

export type AgentChatContextPart = {
  type: "context";
  text: string;
  preview: string;
  status: "complete";
};

export type AgentChatToolPart = {
  type: "tool";
  id: string;
  name: string;
  text: string;
  status: "running" | "complete" | "failed";
  /** (fork) What the code tool rows read: the engine's tool name, its
   * arguments and result, kept as they came (lot C2.1). */
  raw?: ToolCallSource;
};

export type AgentApprovalChoice = "once" | "session" | "always" | "deny";

/** A connector tool stopped for the person by the guard plugin (ADR-0092
 * addendum). "Always" is not offered for it: the connector's own rule, in
 * Settings, is where a tool is allowed for good, so the two never disagree. */
export function isConnectorApproval(command: unknown): boolean {
  return typeof command === "string" && command.startsWith("<mcp__subrosa_connectors__");
}

export type AgentChatApprovalPart = {
  type: "approval";
  id: string;
  sessionId?: string;
  command: string;
  description: string;
  allowPermanent: boolean;
  choice?: AgentApprovalChoice;
  status: "pending" | "resolved";
};

export type AgentChatClarifyPart = {
  type: "clarify";
  id: string;
  sessionId?: string;
  question: string;
  choices: string[];
  answer?: string;
  status: "pending" | "resolved";
};

/** A privilege-escalation (`sudo.request`) the agent is blocked on until the
 * user explicitly approves or denies. `command`/`reason`/`mode` are optional —
 * Hermes may omit any of them, so the card still renders an approve/deny prompt
 * when they're absent. `approved` records the resolution for a revisited
 * transcript. */
export type AgentChatSudoPart = {
  type: "sudo";
  id: string;
  sessionId?: string;
  command?: string;
  reason?: string;
  mode?: "sandboxed" | "unrestricted";
  approved?: boolean;
  status: "pending" | "resolved";
};

/** A `secret.request` the agent is blocked on until the user provides a value.
 * This part NEVER carries the secret value — only the metadata about which
 * secret is wanted (`keyName`) and an optional `reason`. The entered value
 * lives transiently in the input component and is sent straight to the gateway,
 * never onto a part, the turn tree, or any export. */
export type AgentChatSecretPart = {
  type: "secret";
  id: string;
  sessionId?: string;
  keyName?: string;
  reason?: string;
  status: "pending" | "resolved";
};

/** A turn-level condition the user can act on, rendered as a notice card
 * instead of raw error text: `credits` (the balance ran out), `context-overflow`
 * (the request outgrew the model's context / the agent request-size limit and
 * cannot be retried as-is — JUN-169), `upstream-busy` (the model provider is
 * momentarily rate-limited / at capacity — wait and retry, or switch models),
 * `provider-failed` (a genuine upstream 500/502/504 the sidecar's retries could
 * not clear — try again or switch models, never worded as "busy", ADR-0012), or
 * `interrupted` (a reloaded turn that stopped mid agent-loop with no persisted
 * reason — see {@link withInterruptedTurnNotice}). */
export type AgentChatNoticePart = {
  type: "notice";
  kind: "credits" | "context-overflow" | "upstream-busy" | "provider-failed" | "interrupted";
  text: string;
};

/** A mid-run instruction the user steered into a still-working session (feature
 * 06), rendered as a quiet "Steering" system item so the transcript records
 * what the user redirected June toward. It carries only the instruction text —
 * the gateway ack is not part of the transcript. */
export type AgentChatSteeringPart = {
  type: "steering";
  text: string;
  /** Fork (lot C6.3): what the line says it is, when not a steer (a turn or
   * an answer that came from the phone). */
  label?: string;
};

/** A background-process notification Hermes injected as a prompt to wake the
 * agent back up (see {@link parseHermesProcessNotice}). Stored as a `user`
 * message, so it keeps the user role that drives the transcript's "the agent
 * owes a reply" heuristics — but it renders as a quiet expandable process row,
 * never as a message bubble: the user did not write it. */
export type AgentChatProcessPart = HermesProcessNotice & {
  type: "process";
};

/** A built-in image generation result (the `/image` slash command). It lives as
 * an assistant part so the generated image renders inline in the thread — with
 * its own loader and error states — instead of being dropped into the composer
 * as an attachment chip. `dataUrl` is the inline preview shown directly; `path`
 * is the imported workspace file the open/download affordances reuse (the same
 * bridge file flow as any other artifact). Synthesized client-side: it never
 * comes off the gateway message stream, so it carries its bytes inline. */
export type AgentChatImagePart = {
  type: "image";
  status: "running" | "complete" | "error";
  /** The prompt the user typed after `/image`. */
  prompt: string;
  /** Imported workspace path; set once `status === "complete"`. */
  path?: string;
  /** `data:<mime>;base64,…` for the inline preview; set when complete. */
  dataUrl?: string;
  /** Display name of the imported file; set when complete. */
  name?: string;
  /** User-facing failure message; set when `status === "error"`. */
  error?: string;
};

export type AgentChatPart =
  | AgentChatTextPart
  | AgentChatReasoningPart
  | AgentChatContextPart
  | AgentChatToolPart
  | AgentChatApprovalPart
  | AgentChatClarifyPart
  | AgentChatSudoPart
  | AgentChatSecretPart
  | AgentChatNoticePart
  | AgentChatSteeringPart
  | AgentChatProcessPart
  | AgentChatImagePart;

export type AgentChatTurn = {
  id: string;
  role: "user" | "assistant" | "system";
  createdAt: string;
  status: "running" | "complete";
  parts: AgentChatPart[];
  /** True for the opening prompt of a scheduled-routine run — the UI labels it
   * so a cron run reads as a routine rather than a message the user sent. */
  isScheduledRun?: boolean;
};

function sortAgentChatTurns(turns: AgentChatTurn[]) {
  return turns
    .map((turn, index) => ({ turn, index }))
    .sort((a, b) => a.turn.createdAt.localeCompare(b.turn.createdAt) || a.index - b.index)
    .map(({ turn }) => turn);
}

export function buildAgentChatTurns(
  messages: AgentMessageDto[],
  toolEvents: AgentToolEventDto[],
  liveEvents: LiveHermesEvent[] = [],
): AgentChatTurn[] {
  const turns = messages.map(messageToTurn);
  appendPersistedToolEvents(turns, toolEvents);
  appendLiveHermesEvents(turns, liveEvents);
  return sortAgentChatTurns(
    turns.filter((turn) =>
      turn.parts.some((part) => part.type === "tool" || partText(part).trim()),
    ),
  );
}

export type HermesSessionChatTurnsOptions = {
  /** Ids of the messages in `messages` that are still pending: optimistic
   * bubbles for prompts sent from this app and not stored yet. They are stamped
   * on the same clock as live frames, so a live turn can tell whether one of
   * them came after it (see {@link createAssistantTurn}). */
  pendingMessageIds?: ReadonlySet<string>;
};

export function buildHermesSessionChatTurns(
  messages: HermesSessionMessage[],
  liveEvents: LiveHermesEvent[] = [],
  options: HermesSessionChatTurnsOptions = {},
): AgentChatTurn[] {
  const turns: AgentChatTurn[] = [];
  const toolResults = new Map<string, HermesSessionMessage>();
  const clientStampedTurns = new Set<AgentChatTurn>();

  const view = liveTurnView(messages, liveEvents);
  for (const message of view.messages) {
    if (message.role === "tool") {
      const id = message.tool_call_id ?? message.id;
      toolResults.set(id, message);
      const turn =
        lastAssistantTurn(turns) ?? createAssistantTurn(turns, messageTimestamp(message));
      upsertToolPart(turn.parts, {
        id,
        name: toolActivityLabel(message.tool_name ?? undefined),
        text: textFromHermesContent(message.content) ?? "",
        status: "complete",
        raw: { tool: message.tool_name ?? undefined, result: message.content },
      });
      turn.status = "complete";
      continue;
    }

    if (message.role === "user" && isModelSwitchMarker(resolveHermesMessageText(message))) {
      continue;
    }

    const content = displayContentForHermesMessage(message);
    const contextPart = content ? contextCompactionPartForHermesContent(content) : undefined;
    // Parsed off the raw stored text, not `content`: the user-message display
    // pipeline strips scaffolding that the notification's own wrapper needs.
    const processPart = contextPart ? undefined : processNoticePartForHermesMessage(message);

    const turn: AgentChatTurn = {
      id: message.id,
      role: contextPart
        ? "system"
        : message.role === "assistant"
          ? "assistant"
          : message.role === "system"
            ? "system"
            : "user",
      createdAt: messageTimestamp(message),
      status: "complete",
      parts: [],
      isScheduledRun: isScheduledRunMessage(message) || undefined,
    };

    if (contextPart) {
      turn.parts.push(contextPart);
    } else if (processPart) {
      turn.parts.push(processPart);
    } else {
      const reasoning =
        stringValue(message.reasoning, true) ??
        stringValue(message.reasoning_content, true) ??
        textFromHermesContent(message.reasoning_details);
      if (reasoning) {
        turn.parts.push({
          type: "reasoning",
          text: reasoning,
          status: "complete",
        });
      }

      for (const call of parseToolCalls(message.tool_calls)) {
        const result = toolResults.get(call.id);
        turn.parts.push({
          type: "tool",
          id: call.id,
          name: toolActivityLabel(call.name, call.arguments),
          text: textFromHermesContent(result?.content) ?? stringifyObject(call.arguments) ?? "",
          status: "complete",
          raw: { tool: call.name, args: call.arguments, result: result?.content },
        });
      }

      if (content) {
        turn.parts.push(
          (turn.role === "assistant"
            ? (creditsNoticeFromTurnText(content) ??
              persistedUpstreamBusyNotice(content) ??
              persistedContextOverflowNotice(content) ??
              persistedProviderFailureNotice(content))
            : undefined) ?? {
            type: "text",
            text: content,
            status: "complete",
          },
        );
      }
    }

    if (turn.parts.length) {
      turns.push(turn);
      if (options.pendingMessageIds?.has(message.id)) clientStampedTurns.add(turn);
    }
  }

  const storedTurns = turns.length;
  appendLiveHermesEvents(turns, liveEvents, clientStampedTurns);
  // A live text a stored copy already shows further gives way to it.
  for (const turn of turns.slice(storedTurns)) {
    turn.parts = turn.parts.filter(
      (part) => part.type !== "text" || !view.hidesLiveText(part.text),
    );
  }
  return sortAgentChatTurns(
    turns.filter((turn) =>
      turn.parts.some((part) => part.type === "tool" || partText(part).trim()),
    ),
  );
}

// The live frames and the stored transcript of a turn overlap; the module
// that lines them up (live-turn-overlap.ts) reads them through this module's
// own parsing, so both sides are seen exactly as the render sees them.
const liveTurnOverlap = createLiveTurnOverlap({
  liveParts: (events) => {
    const turns: AgentChatTurn[] = [];
    appendLiveHermesEvents(turns, events);
    return turns.flatMap((turn) => turn.parts);
  },
  isTerminal: (type) => isTerminalHermesEvent(type),
  // A continuation Hermes stores mid-turn (output cut off) is not a prompt.
  isPrompt: (message) =>
    message.role === "user" &&
    !resolveHermesMessageText(message).trimStart().startsWith("[System:"),
  // A prompt sent from this app and not stored yet (see `pendingMessageIds`).
  isPending: (message) => message.id.startsWith("pending:"),
  promptText: (message) => visiblePromptText(resolveHermesMessageText(message)),
  promptWords: (message) => promptWords(resolveHermesMessageText(message)),
  sentWords: (text) => promptWords(text),
  storedText: (message) => displayContentForHermesMessage(message),
  toolCalls: (message) => parseToolCalls(message.tool_calls),
  completedTurn: (messages) => hermesMessagesShowCompletedTurn(messages),
});
const liveTurnView = liveTurnOverlap.liveTurnView;
export const { liveTurns, liveReplyPieces, coveredTurns, turnRunning } = liveTurnOverlap;

// A turn that stopped mid agent-loop leaves the transcript ending on a tool
// result the model never responded to: the follow-up model call failed and the
// runtime gave up (e.g. a 502 `upstream_provider_failed` after its retries — the
// deliberately-hard provider failure of ADR-0012), or the app closed mid-turn.
// None of that persists as an error message (unlike a rate limit, Hermes writes
// no assistant row for the dead call), so a session rebuilt from the DB shows
// the tool result and simply stops, with no sign it was cut off — the reported
// symptom of a chat that "did nothing for hours". The live `error` frame that
// ADR-0012's addendum surfaces is in-memory only and gone after a reload, so the
// persisted message shape is the sole durable signal.
//
// The signal is at the message level, not the rendered parts: an agent loop only
// ends by emitting a plain assistant *answer* (no tool calls), so a completed
// session never ends on a tool result — that always draws a following model
// turn. A trailing `tool` message (or a trailing assistant message that emitted
// tool calls but never resolved) therefore means the loop was cut off. The
// caller must confirm the session is idle first — a still-working session sits
// on a tool result only because the next model call is legitimately in flight,
// and a session awaiting user input (approval / clarify) is not interrupted.
export function hermesMessagesEndInterrupted(messages: HermesSessionMessage[]): boolean {
  const last = messages.at(-1);
  if (!last) return false;
  if (last.role === "tool") return true;
  if (last.role === "assistant") return parseToolCalls(last.tool_calls).length > 0;
  return false;
}

/** True when an assistant message exists after the latest user message — i.e.
 * the model has spoken since the user last did. This alone does NOT mean the
 * turn is over: an agent loop persists its mid-turn commentary and its
 * tool-calling assistant rows as it goes, so it is true from the loop's first
 * step onward. Use it only to tell "the model has started answering" apart from
 * "nothing came back yet"; use {@link hermesMessagesShowCompletedTurn} to decide
 * whether the turn has actually ended. */
export function hermesMessagesHaveAssistantReply(messages: HermesSessionMessage[]): boolean {
  let latestUserIndex = -1;
  let latestAssistantIndex = -1;
  messages.forEach((message, index) => {
    if (message.role === "user") {
      latestUserIndex = index;
    } else if (message.role === "assistant") {
      latestAssistantIndex = index;
    }
  });
  if (latestAssistantIndex < 0) return false;
  if (latestUserIndex < 0) return true;
  return latestAssistantIndex > latestUserIndex;
}

/**
 * True when the persisted transcript shows a turn that actually ENDED: the model
 * has answered since the user's last message *and* the transcript is not sitting
 * mid agent-loop (see {@link hermesMessagesEndInterrupted}).
 *
 * This is the message-shape half of ADR-0016's two-authority rule. It is
 * deliberately one-directional: it can only ever settle a turn it can prove is
 * closed, never one it merely fails to see progress on. "An assistant row exists
 * after the user's" is NOT that proof — Hermes persists mid-turn commentary
 * (`message.interim`) and every tool-calling assistant row as the loop runs, so
 * that weaker test goes true a couple of seconds into any tool-using turn and
 * settling on it made the app declare a running turn finished (stop button back
 * to send, live buffer dropped, "This turn stopped before it finished" notice on
 * a turn that then carried on). A turn that dies mid-loop leaves the transcript
 * open forever, so it is never settled here — the runtime's own
 * `session.active_list` is the other authority and clears those.
 */
export function hermesMessagesShowCompletedTurn(messages: HermesSessionMessage[]): boolean {
  return hermesMessagesHaveAssistantReply(messages) && !hermesMessagesEndInterrupted(messages);
}

// Append an `interrupted` notice to the final turn when the session ended mid
// agent-loop (see {@link hermesMessagesEndInterrupted}) and the caller has
// confirmed it is idle. Returns the input unchanged when it did not, when there
// are no turns, or when the final turn already carries a notice (a live
// credits / upstream-busy / overflow frame is more specific and wins) — so it is
// safe to wrap every render. Pure: it copies the mutated turn, never edits it in
// place.
export function withInterruptedTurnNotice(
  turns: AgentChatTurn[],
  options: { interrupted: boolean },
): AgentChatTurn[] {
  const last = turns[turns.length - 1];
  if (!options.interrupted || !last || last.parts.some((part) => part.type === "notice")) {
    return turns;
  }
  const notice: AgentChatNoticePart = { type: "notice", kind: "interrupted", text: "" };
  return [...turns.slice(0, -1), { ...last, parts: [...last.parts, notice] }];
}

// Contraction/possessive enclitics the gateway tokenizes as their own chunk
// (`'s`, `'re`, `'t`, …). When it reassembles a streamed message for storage
// it strips the leading space off the chunk that follows one, so the next
// word glues on: "it's not" persists as "it'snot", "Mac's camera" as
// "Mac'scamera". The damage is in the persisted text and survives reloads, so
// the live-stream reconciliation (whitespaceLossyCopyOf) can't undo it — this
// repairs it at display time.
const CONTRACTION_GLUE = /([A-Za-z])('(?:s|re|ve|ll|m|d|t))(?=[A-Za-z])/gi;

/**
 * Re-inserts the space a gateway streaming-reassembly bug drops after a
 * contraction or possessive ("it'snot" -> "it's not"). Pure and idempotent:
 * already-spaced text has no match. Deliberately conservative — it skips an
 * apostrophe preceded by "s" so a plural possessive glued to the next word
 * ("kids'toys") is left untouched rather than mis-split into "kids't oys".
 * Apply only to assistant prose (never code spans, URLs, or user text).
 */
export function repairContractionSpacing(text: string): string {
  return text.replace(CONTRACTION_GLUE, (whole, pre: string, enclitic: string) =>
    pre.toLowerCase() === "s" ? whole : `${pre}${enclitic} `,
  );
}

export function completedHermesMessageText(events: LiveHermesEvent[]) {
  const turn = buildAgentChatTurns([], [], events)
    .filter((item) => item.role === "assistant")
    .at(-1);
  const text = turn?.parts
    .filter((part): part is AgentChatTextPart => part.type === "text")
    .map((part) => part.text)
    .join("")
    .trim();
  return turn?.status === "complete" ? (text ?? "") : "";
}

// A turn that died on a billing failure reaches us as the raw provider error
// ("Error: Error code: 402 - {... 'insufficient_credits'}") — persisted as the
// assistant's text, or carried by a live error/message.complete event. Surface
// it as a first-class notice instead of leaking the raw error string.
function creditsNotice(text: string): AgentChatNoticePart | undefined {
  return isInsufficientCreditsMessage(text) ? { type: "notice", kind: "credits", text } : undefined;
}

// A turn that died because the request outgrew the model's context (or the
// agent request-size limit) reaches us as a raw provider/gateway error
// ("Context length exceeded (…). Cannot compress further.", "prompt_too_long
// …maximum context length"). Surface it as a first-class notice — on a single
// oversized turn there is nothing to compress, so retrying as-is only loops
// (JUN-169). Unlike a billing failure the wording never starts with "Error:",
// so this matches the overflow phrases anywhere in the text.
function contextOverflowNotice(text: string): AgentChatNoticePart | undefined {
  return isContextOverflowMessage(text)
    ? { type: "notice", kind: "context-overflow", text }
    : undefined;
}

// Persisted/reloaded turns carry no failure flag (the stored message has no
// status field), so only the unambiguous error sentinels may fold. An ordinary
// saved answer that discusses "the maximum context length" must stay text, not
// reload as a notice that drops the real answer (JUN-169). Mirrors the credits
// path's reliance on the "Error:" text prefix for the same persisted case.
function persistedContextOverflowNotice(text: string): AgentChatNoticePart | undefined {
  return isContextOverflowErrorSentinel(text)
    ? { type: "notice", kind: "context-overflow", text }
    : undefined;
}

// A turn that died because the model provider was momentarily rate-limited / at
// capacity (June API `upstream_rate_limited`, the raw gateway
// `UPSTREAM_RATE_LIMIT`, or the Hermes retry wrapper's "HTTP 429" text) folds
// into a "busy, retry shortly" card instead of a raw error. Unlike a context
// overflow the tokens never occur in ordinary prose, so the same matcher serves
// both the live and persisted paths — no strict/loose split needed.
function upstreamBusyNotice(text: string): AgentChatNoticePart | undefined {
  return isUpstreamRateLimitedMessage(text)
    ? { type: "notice", kind: "upstream-busy", text }
    : undefined;
}

// The persisted counterpart of upstreamBusyNotice: a reloaded turn carries no
// failure flag, so only the strict rate-limit sentinel may fold — a saved answer
// that discusses "rate limits" in prose must stay text (mirrors the credits and
// context-overflow persisted paths).
function persistedUpstreamBusyNotice(text: string): AgentChatNoticePart | undefined {
  return isUpstreamRateLimitedErrorSentinel(text)
    ? { type: "notice", kind: "upstream-busy", text }
    : undefined;
}

// A turn that died on a genuine provider failure (an upstream 500/502/504 the
// sidecar's backed-off retries could not clear). Kept distinct from the busy
// notice on purpose — ADR-0012: a 5xx must never claim the model is merely
// busy — but the recovery the user can act on has the same shape (try again,
// or switch models), so it folds into a first-class notice instead of a raw
// "upstream_provider_failed" error dump.
function providerFailureNotice(text: string): AgentChatNoticePart | undefined {
  return isUpstreamProviderFailureMessage(text)
    ? { type: "notice", kind: "provider-failed", text }
    : undefined;
}

// The persisted counterpart of providerFailureNotice: a reloaded turn carries
// no failure flag, so only the strict sentinel may fold — a saved answer that
// discusses provider failures in prose must stay text (mirrors the credits,
// busy, and context-overflow persisted paths).
function persistedProviderFailureNotice(text: string): AgentChatNoticePart | undefined {
  return isUpstreamProviderFailureErrorSentinel(text)
    ? { type: "notice", kind: "provider-failed", text }
    : undefined;
}

// Resolve the most specific actionable notice for a failed turn's text: a
// billing failure first (most specific), then a rate limit, then a context
// overflow, then a genuine provider failure (least specific).
function turnNotice(text: string): AgentChatNoticePart | undefined {
  return (
    creditsNotice(text) ??
    upstreamBusyNotice(text) ??
    contextOverflowNotice(text) ??
    providerFailureNotice(text)
  );
}

// Assistant text only counts as a billing failure when it's the runtime's
// error sentinel ("Error: <provider error>") — June talking *about* credits in
// prose must stay ordinary text.
function creditsNoticeFromTurnText(text: string): AgentChatNoticePart | undefined {
  return /^\s*error\b/i.test(text) ? creditsNotice(text) : undefined;
}

function messageToTurn(message: AgentMessageDto): AgentChatTurn {
  const notice =
    message.role === "assistant"
      ? (creditsNoticeFromTurnText(message.content) ??
        persistedUpstreamBusyNotice(message.content) ??
        persistedContextOverflowNotice(message.content) ??
        persistedProviderFailureNotice(message.content))
      : undefined;
  return {
    id: message.id,
    role:
      message.role === "assistant" ? "assistant" : message.role === "system" ? "system" : "user",
    createdAt: message.createdAt,
    status: "complete",
    parts: [notice ?? { type: "text", text: message.content, status: "complete" }],
  };
}

function appendPersistedToolEvents(turns: AgentChatTurn[], toolEvents: AgentToolEventDto[]) {
  // A single synthetic turn that collects events newer than every persisted
  // assistant message (an in-flight turn that has not been persisted yet).
  let trailingTurn: AgentChatTurn | undefined;
  for (const event of toolEvents) {
    const status = toolStatus(event.status);
    let turn: AgentChatTurn | undefined;
    if (event.createdAt) {
      turn = assistantTurnForTimestamp(turns, event.createdAt);
      if (!turn) {
        trailingTurn ??= createAssistantTurn(turns, event.createdAt);
        turn = trailingTurn;
      }
    } else {
      turn = lastAssistantTurn(turns);
      if (!turn) {
        trailingTurn ??= createAssistantTurn(turns, event.createdAt);
        turn = trailingTurn;
      }
    }
    upsertToolPart(turn.parts, {
      id: event.id,
      name: event.toolName,
      text: event.summary,
      status,
    });
    if (turn === trailingTurn) {
      turn.status = status === "running" ? "running" : "complete";
    }
  }
}

function assistantTurnForTimestamp(turns: AgentChatTurn[], createdAt: string | undefined) {
  if (!createdAt) return undefined;
  for (const turn of turns) {
    if (turn.role !== "assistant") continue;
    if (turn.createdAt >= createdAt) return turn;
  }
  return undefined;
}

function appendLiveHermesEvents(
  turns: AgentChatTurn[],
  events: LiveHermesEvent[],
  clientStampedTurns?: ReadonlySet<AgentChatTurn>,
) {
  let currentAssistant: AgentChatTurn | null = null;
  // Hermes 0.19 seals mid-turn commentary as `message.interim`; remember the
  // bubble it produced so a previewed final (`response_previewed`) can fold
  // back into it instead of duplicating the text as a second turn.
  let lastInterimAssistant: AgentChatTurn | null = null;
  const toolCreatedTurns = new Set<AgentChatTurn>();
  // Frames went missing where a socket dropped (a turn that went on into a new
  // connection epoch, live-turn-ledger.ts): what streams after it starts a
  // text of its own, unless the reconnection gave back the missed text (an
  // `inflight` delta); a sealed commentary after it is read against that text
  // alone (what came before may be another message whose seal was lost).
  const epochOfTurn = new Map<string, number>();
  const textsAfterCut = new WeakSet<AgentChatPart>();
  // Turns that went on across a dropped socket: the seal of a commentary may
  // have gone with it, so their final text is read against what follows their
  // last tool row alone (Hermes' final reply is the text after its last step).
  const turnsAcrossCut = new Set<string>();
  // Turns a resume found missing nothing but a tool step may have, unseen:
  // the next text tells (live-turn-ledger.ts, `continuous`).
  const stepMaybeMissed = new Set<string>();
  const completeStep = (turn: AgentChatTurn, sealed: string) => {
    turn.parts = completeStepText(turn.parts, sealed);
  };
  const sealSinceCut = (turn: AgentChatTurn, sealed: string, key?: string) => {
    if (key && turnsAcrossCut.has(key)) {
      completeStep(turn, sealed);
      return;
    }
    let at = turn.parts.length - 1;
    while (at >= 0 && !textsAfterCut.has(turn.parts[at] as AgentChatPart)) at -= 1;
    if (at < 0) {
      completeAssistantTextPart(turn.parts, sealed);
      return;
    }
    const since = turn.parts.slice(at);
    completeAssistantTextPart(since, sealed);
    turn.parts = [...turn.parts.slice(0, at), ...since];
  };

  for (const event of events) {
    const text = eventText(event);
    if (event.type === STEER_EVENT_TYPE) {
      // A user instruction steered into the running turn (feature 06). It is a
      // local, first-party event — not a Hermes frame — so it gets its own
      // quiet system turn at its `receivedAt` order. Close any open assistant
      // turn so the instruction reads as a beat between what June was doing and
      // what it does next.
      const instruction = steeringPartText(event.payload).trim();
      if (instruction) {
        turns.push({
          id: `steering:${event.receivedAt}:${turns.length}`,
          role: "system",
          createdAt: event.receivedAt,
          status: "complete",
          parts: [{ type: "steering", text: instruction, ...steeringPartLabel(event.payload) }],
        });
        currentAssistant = null;
      }
      continue;
    }

    if (event.type === "message.start") {
      currentAssistant = createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
      currentAssistant.status = "running";
      lastInterimAssistant = null;
      continue;
    }

    const lastEpoch = event.turn ? epochOfTurn.get(event.turn) : undefined;
    const afterCut =
      lastEpoch !== undefined && event.epoch !== undefined && event.epoch !== lastEpoch;
    if (event.turn && event.epoch !== undefined) epochOfTurn.set(event.turn, event.epoch);
    // So did a turn a resume gave text back to (`resumed`, live-turn-ledger.ts);
    // one that missed nothing (`continuous`) simply goes on.
    const resumed = (event.payload as Record<string, unknown> | undefined)?.resumed === true;
    const continuous = (event.payload as Record<string, unknown> | undefined)?.continuous === true;
    if ((afterCut || resumed) && event.turn && !continuous) turnsAcrossCut.add(event.turn);

    if (event.type === "message.delta") {
      currentAssistant ??= createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
      currentAssistant.status = "running";
      const missedText = (event.payload as Record<string, unknown> | undefined)?.inflight === true;
      // A resume that missed no text: a tool step with no text may still have
      // gone by unseen, and only the first text after it can show it (Hermes
      // opens a step's text with a paragraph break); later ones run on.
      const afterUnseenStep = Boolean(event.turn && stepMaybeMissed.has(event.turn));
      if (continuous && event.turn) stepMaybeMissed.add(event.turn);
      else if (event.turn) stepMaybeMissed.delete(event.turn);
      // In a turn that went on across a dropped socket, a text opening on a
      // paragraph break may follow a tool step whose frames went missing: it
      // starts a text of its own rather than run on from the commentary.
      const newStep =
        Boolean(event.turn && (turnsAcrossCut.has(event.turn) || afterUnseenStep)) &&
        deltaEventText(event).startsWith("\n\n") &&
        [...currentAssistant.parts].reverse().find((part) => !isSubagentPart(part))?.type ===
          "text";
      if (newStep && afterUnseenStep && event.turn) turnsAcrossCut.add(event.turn);
      if ((afterCut && !missedText) || newStep) {
        const fresh: AgentChatTextPart = { type: "text", text: "", status: "running" };
        currentAssistant.parts.push(fresh);
        textsAfterCut.add(fresh);
      }
      appendStreamedText(currentAssistant.parts, deltaEventText(event));
      continue;
    }

    if (event.type === "message.interim") {
      // Hermes 0.19 seals mid-turn assistant commentary (before tool calls or
      // the final answer) as its own event. Render it as a completed bubble and
      // remember it, so a message.complete that only extends this preview folds
      // back in instead of duplicating the text.
      if (text) {
        currentAssistant ??= createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
        sealSinceCut(currentAssistant, text, event.turn);
        currentAssistant.status = "complete";
        completeRunningParts(currentAssistant.parts);
        lastInterimAssistant = currentAssistant;
        currentAssistant = null;
      }
      continue;
    }

    if (event.type === "message.complete") {
      const payload = event.payload as Record<string, unknown> | undefined;
      // Only what the turn said: a completion with no text (an empty reply,
      // the end the app records for a stopped turn) has nothing to show, and
      // its `status` ("complete") is not words.
      const text = deltaEventText(event);
      // Hermes 0.19: when the final response only extends an interim preview
      // (response_previewed), settle it back into that same bubble so the
      // preview is not duplicated as a second turn.
      const previewText = lastInterimAssistant
        ? assistantTextFromParts(lastInterimAssistant.parts)
        : "";
      const settlesInterimPreview = Boolean(
        payload?.response_previewed === true &&
          lastInterimAssistant &&
          text &&
          (text.startsWith(previewText) || previewText.startsWith(text)),
      );
      if (settlesInterimPreview && lastInterimAssistant) {
        currentAssistant = lastInterimAssistant;
      }
      currentAssistant ??= createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
      // A billing failure is recognizable from its "Error:" text prefix; a
      // context overflow is not, so only fold it when the turn actually failed
      // — an ordinary sentence that mentions "context length" stays prose.
      const failed = stringValue(payload?.status)?.toLowerCase() === "error";
      const notice = text
        ? (creditsNoticeFromTurnText(text) ??
          (failed
            ? (upstreamBusyNotice(text) ??
              contextOverflowNotice(text) ??
              providerFailureNotice(text))
            : undefined))
        : undefined;
      if (notice) {
        // The complete text is authoritative for the turn (see
        // completeAssistantTextPart); when it's a billing failure, any
        // partially streamed text is superseded along with it.
        currentAssistant.parts = currentAssistant.parts.filter((part) => part.type !== "text");
        currentAssistant.parts.push(notice);
      } else if (text && event.turn && turnsAcrossCut.has(event.turn)) {
        completeStep(currentAssistant, text);
      } else if (text) {
        completeAssistantTextPart(currentAssistant.parts, text);
      }
      currentAssistant.status = "complete";
      completeRunningParts(currentAssistant.parts);
      currentAssistant = null;
      lastInterimAssistant = null;
      continue;
    }

    if (event.type === "thinking.delta" || event.type === "reasoning.delta") {
      currentAssistant ??= createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
      currentAssistant.status = "running";
      appendReasoningPart(currentAssistant.parts, deltaEventText(event));
      continue;
    }

    if (event.type.startsWith("subagent.")) {
      // Delegated subagents (the model's `delegate_task`) stream their own
      // lifecycle: subagent.start / .tool / .progress / .thinking / .complete,
      // each carrying the subagent's goal and identity. The gateway forwards
      // them over the same socket as everything else; without this branch they
      // were silently dropped and the spawn never appeared in the chat. Render
      // each subagent as a tool-style row keyed by its id, so N parallel
      // subagents show as N live rows that resolve as they finish.
      if (!currentAssistant) {
        currentAssistant = createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
        toolCreatedTurns.add(currentAssistant);
      }
      const payload = event.payload as Record<string, unknown> | undefined;
      const subagentId = stringValue(payload?.subagent_id);
      const taskIndexRaw = payload?.task_index;
      const taskIndex = typeof taskIndexRaw === "number" ? taskIndexRaw : undefined;
      const key = subagentId ?? (taskIndex !== undefined ? `task-${taskIndex}` : "subagent");
      const partId = `subagent:${key}`;
      const goal = stringValue(payload?.goal);
      const taskCountRaw = payload?.task_count;
      const taskCount = typeof taskCountRaw === "number" ? taskCountRaw : undefined;
      // Keep the richest label we have seen for this subagent: progress and
      // tool events often omit the goal, and downgrading to the generic
      // "Subagent" would make the row flicker. Prefer the goal, else the name
      // already shown, else a task-position label.
      const existingName = currentAssistant.parts.find(
        (part): part is AgentChatToolPart => part.type === "tool" && part.id === partId,
      )?.name;
      const label = goal
        ? `Subagent: ${goal}`
        : (existingName ??
          (taskCount && taskCount > 1 && taskIndex !== undefined
            ? `Subagent ${taskIndex + 1} of ${taskCount}`
            : "Subagent"));
      // Terminal on `subagent.complete` or any failure-flavored subtype the
      // gateway might add (fail/cancel/timeout/abort/interrupt). Keyed off the
      // subtype, not a fixed allow-list, so a new terminal event can't strand
      // a row as "running" forever.
      const subtype = event.type.slice("subagent.".length).toLowerCase();
      const reportedStatus = stringValue(payload?.status)?.toLowerCase() ?? "";
      const failurePattern = /fail|error|cancel|timeout|abort|interrupt/;
      const failed = failurePattern.test(subtype) || failurePattern.test(reportedStatus);
      const completed = subtype === "complete" || subtype === "done" || failed;
      const status: AgentChatToolPart["status"] = completed
        ? failed
          ? "failed"
          : "complete"
        : "running";
      if (status === "running") {
        currentAssistant.status = "running";
      } else if (toolCreatedTurns.has(currentAssistant)) {
        currentAssistant.status = "complete";
      }
      // The live line: a completion summary, else whatever the subagent is
      // doing now (its latest tool preview).
      const activity =
        stringValue(payload?.summary) ??
        stringValue(payload?.tool_preview) ??
        (completed ? undefined : stringValue(payload?.text));
      upsertToolPart(currentAssistant.parts, {
        id: partId,
        name: label,
        text: activity ?? "",
        status,
      });
      continue;
    }

    if (event.type.startsWith("tool.")) {
      if (event.type === "tool.output_risk") {
        // Hermes 0.19 risk metadata, not a tool lifecycle frame. Falling into
        // the tool-card branch below would reopen a completed card as generic
        // progress, so skip it until June has a dedicated risk surface.
        continue;
      }
      if (isClarifyToolEvent(event)) {
        if (event.type.includes("complete") || event.type.includes("fail")) {
          completePendingClarifyParts((currentAssistant ?? lastAssistantTurn(turns))?.parts ?? []);
        }
        continue;
      }
      const payload = event.payload as Record<string, unknown> | undefined;
      const name =
        stringValue(payload?.name) ??
        stringValue(payload?.tool_name) ??
        stringValue(payload?.tool) ??
        "tool";
      const key = toolEventKey(event);
      if (!currentAssistant) {
        // Hermes seals the commentary (`message.interim`) between a tool's
        // announcement and its call's start: the announced row, left last
        // in the sealed turn, is this tool's, which gets the row it opens
        // (a frame naming it without an id continues it there).
        const sealed = lastInterimAssistant?.parts;
        const last = sealed && [...sealed].reverse().find((part) => !isSubagentPart(part));
        if (sealed && last?.type === "tool" && last.id === name) {
          sealed.splice(sealed.indexOf(last), 1);
        }
        currentAssistant = createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
        toolCreatedTurns.add(currentAssistant);
      }
      const status = toolEventStatus(event);
      if (status === "running") {
        currentAssistant.status = "running";
      } else if (toolCreatedTurns.has(currentAssistant)) {
        // A turn that exists only because of tool events has nothing left to
        // stream once its tool reaches a terminal state.
        currentAssistant.status = "complete";
      }
      const parts = currentAssistant.parts;
      if (key !== name && !parts.some((part) => part.type === "tool" && part.id === key)) {
        // `tool.generating` names the tool before its call has an id: that
        // row becomes the call's (the first frame with its id, `tool.start`
        // or, that one lost, the next), as the stored copy will show it. Only
        // the latest row: one with something drawn after it announced an
        // earlier call, whose own frames went missing.
        const named = [...parts].reverse().find((part) => !isSubagentPart(part));
        if (named?.type === "tool" && named.id === name) named.id = key;
      }
      upsertToolPart(currentAssistant.parts, {
        id: key,
        name: toolActivityLabel(name, payload),
        text,
        status,
        raw: liveToolRaw(event.type, name, payload, text),
      });
      continue;
    }

    if (event.type === "clarify.request") {
      currentAssistant ??= createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
      currentAssistant.status = "running";
      const payload = event.payload as Record<string, unknown> | undefined;
      upsertClarifyPart(currentAssistant.parts, {
        id:
          stringValue(payload?.request_id) ??
          stringValue(payload?.id) ??
          `clarify:${event.receivedAt}`,
        sessionId: event.session_id,
        question:
          stringValue(payload?.question, true) ?? "Hermes needs clarification before continuing.",
        choices: stringArrayValue(payload?.choices),
        status: "pending",
      });
      continue;
    }

    if (event.type === "clarify.response") {
      const payload = event.payload as Record<string, unknown> | undefined;
      upsertClarifyPart((currentAssistant ?? lastAssistantTurn(turns))?.parts ?? [], {
        id:
          stringValue(payload?.request_id) ??
          stringValue(payload?.id) ??
          `clarify:${event.receivedAt}`,
        sessionId: event.session_id,
        question: stringValue(payload?.question, true) ?? "",
        choices: stringArrayValue(payload?.choices),
        answer: stringValue(payload?.answer, true) ?? "",
        status: "resolved",
      });
      continue;
    }

    if (event.type === "approval.request") {
      currentAssistant ??= createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
      currentAssistant.status = "running";
      const payload = event.payload as Record<string, unknown> | undefined;
      const approvalId =
        stringValue(payload?.request_id) ??
        stringValue(payload?.id) ??
        `approval:${event.receivedAt}`;
      // A check's rule, so the person's "always" can be kept by the app.
      rememberCheckRule(event.session_id, approvalId, payload?.pattern_key, payload?.description);
      // A code rule's card, so its "always" keeps the rules it shows.
      rememberRuleApproval(
        event.session_id,
        approvalId,
        payload?.pattern_key,
        payload?.description,
      );
      const asked =
        stringValue(payload?.description, true) ?? "Hermes needs approval before continuing.";
      upsertApprovalPart(currentAssistant.parts, {
        id: approvalId,
        command: stringValue(payload?.command, true) ?? "",
        description: ruleApprovalDescription(asked) ?? checkApprovalDescription(asked),
        sessionId: event.session_id,
        allowPermanent:
          payload?.allow_permanent !== false &&
          !isConnectorApproval(payload?.command) &&
          checkApprovalAllowsAlways(payload?.description) &&
          ruleApprovalAllowsAlways(payload?.description),
        status: "pending",
      });
      continue;
    }

    if (event.type === "approval.response") {
      const payload = event.payload as Record<string, unknown> | undefined;
      upsertApprovalPart((currentAssistant ?? lastAssistantTurn(turns))?.parts ?? [], {
        id:
          stringValue(payload?.request_id) ??
          stringValue(payload?.id) ??
          `approval:${event.receivedAt}`,
        command: stringValue(payload?.command, true) ?? "",
        description:
          ruleApprovalDescription(payload?.description) ??
          checkApprovalDescription(stringValue(payload?.description, true) ?? ""),
        sessionId: event.session_id,
        allowPermanent:
          payload?.allow_permanent !== false &&
          checkApprovalAllowsAlways(payload?.description) &&
          ruleApprovalAllowsAlways(payload?.description),
        choice: approvalChoiceValue(payload?.choice),
        status: "resolved",
      });
      continue;
    }

    if (event.type === "sudo.request") {
      currentAssistant ??= createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
      currentAssistant.status = "running";
      const payload = event.payload as Record<string, unknown> | undefined;
      upsertSudoPart(currentAssistant.parts, {
        id:
          stringValue(payload?.request_id) ??
          stringValue(payload?.id) ??
          `sudo:${event.receivedAt}`,
        sessionId: event.session_id,
        command: stringValue(payload?.command, true),
        reason: stringValue(payload?.reason, true),
        mode: parseHermesMode(payload?.mode),
        status: "pending",
      });
      continue;
    }

    if (event.type === "sudo.response") {
      const payload = event.payload as Record<string, unknown> | undefined;
      // Hermes spells the outcome `granted`; `approved` is accepted as a synonym
      // so a slightly different gateway build still resolves the card.
      const granted =
        typeof payload?.granted === "boolean"
          ? payload.granted
          : typeof payload?.approved === "boolean"
            ? payload.approved
            : undefined;
      upsertSudoPart((currentAssistant ?? lastAssistantTurn(turns))?.parts ?? [], {
        id:
          stringValue(payload?.request_id) ??
          stringValue(payload?.id) ??
          `sudo:${event.receivedAt}`,
        sessionId: event.session_id,
        mode: parseHermesMode(payload?.mode),
        approved: granted,
        status: "resolved",
      });
      continue;
    }

    if (event.type === "secret.request") {
      currentAssistant ??= createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
      currentAssistant.status = "running";
      const payload = event.payload as Record<string, unknown> | undefined;
      // Read ONLY the metadata fields — never `value`/`api_key`, even if the
      // gateway erroneously includes them, so the secret value can never reach
      // a part or the serialized turn tree.
      upsertSecretPart(currentAssistant.parts, {
        id:
          stringValue(payload?.request_id) ??
          stringValue(payload?.id) ??
          `secret:${event.receivedAt}`,
        sessionId: event.session_id,
        keyName:
          stringValue(payload?.key_name) ??
          stringValue(payload?.keyName) ??
          stringValue(payload?.key) ??
          stringValue(payload?.name),
        reason: stringValue(payload?.reason, true),
        status: "pending",
      });
      continue;
    }

    if (event.type === "secret.response") {
      const payload = event.payload as Record<string, unknown> | undefined;
      // Again metadata only: the response carries a `provided` flag, never the
      // value the user typed.
      upsertSecretPart((currentAssistant ?? lastAssistantTurn(turns))?.parts ?? [], {
        id:
          stringValue(payload?.request_id) ??
          stringValue(payload?.id) ??
          `secret:${event.receivedAt}`,
        sessionId: event.session_id,
        status: "resolved",
      });
      continue;
    }

    if (event.type === "error") {
      currentAssistant ??= createAssistantTurnAfter(turns, event.receivedAt, clientStampedTurns);
      const notice = text ? turnNotice(text) : undefined;
      if (notice) {
        currentAssistant.parts.push(notice);
      } else {
        upsertToolPart(currentAssistant.parts, {
          id: `error:${event.receivedAt}`,
          name: "Error",
          text: text || "The agent reported an error.",
          status: "failed",
        });
      }
      currentAssistant.status = "complete";
      completeRunningParts(currentAssistant.parts);
      currentAssistant = null;
    }
  }
}

function createAssistantTurn(turns: AgentChatTurn[], createdAt: string) {
  return createAssistantTurnAfter(turns, createdAt);
}

function createAssistantTurnAfter(
  turns: AgentChatTurn[],
  createdAt: string,
  clientStampedTurns?: ReadonlySet<AgentChatTurn>,
) {
  // A live assistant turn's `createdAt` is the client's event receive time,
  // while the user/persisted turns it follows carry server timestamps. Those
  // clocks differ (Hermes stores a prompt at turn start, after it has already
  // announced the reply), so a raw sort by `createdAt` can float the assistant
  // above the user turn that triggered it — surfacing as a duplicated,
  // misplaced "Thinking…" (the mis-sorted turn shows its own indicator while
  // the gap indicator also fires because the user turn is now last). Clamp to
  // the latest turn it can have followed so an appended turn never sorts before
  // the turns it causally follows; the sort's index tiebreak then keeps a
  // same-timestamp user turn first.
  //
  // "Can have followed" excludes one kind of turn: a pending prompt (sent from
  // this app, not stored yet) stamped after the frame arrived. It is on the
  // same clock as the frame, so the comparison is exact, and it means the
  // prompt came later. Clamping to it restamped a finished reply with the next
  // prompt's time and rendered it under that prompt.
  const latestExisting = turns.reduce((latest, existing) => {
    if (clientStampedTurns?.has(existing) && existing.createdAt > createdAt) return latest;
    return existing.createdAt > latest ? existing.createdAt : latest;
  }, "");
  const orderedCreatedAt = latestExisting > createdAt ? latestExisting : createdAt;
  // The `turns.length` suffix keeps ids unique when several turns are created
  // within the same millisecond, while staying deterministic across rebuilds
  // of the same event list (these ids are used as React keys).
  const turn: AgentChatTurn = {
    id: `assistant:${orderedCreatedAt}:${turns.length}`,
    role: "assistant",
    createdAt: orderedCreatedAt,
    status: "running",
    parts: [],
  };
  turns.push(turn);
  return turn;
}

function lastAssistantTurn(turns: AgentChatTurn[]) {
  for (let index = turns.length - 1; index >= 0; index -= 1) {
    if (turns[index]?.role === "assistant") return turns[index];
  }
  return undefined;
}

// `message.complete` carries the authoritative full text for the turn, so we
// reconcile it against the concatenation of every streamed text part rather
// than only the last one (a turn can interleave text -> tool -> text).
// Concatenated text of an assistant turn's text parts. Used to decide whether a
// Hermes 0.19 final response merely extends an interim preview (feature 20).
function assistantTextFromParts(parts: AgentChatPart[]) {
  return parts
    .filter((part): part is AgentChatTextPart => part.type === "text")
    .map((part) => part.text)
    .join("");
}

function appendReasoningPart(parts: AgentChatPart[], delta: string) {
  if (!delta || delta === "thinking.delta" || delta === "reasoning.delta") return;
  const last = parts.at(-1);
  if (last?.type === "reasoning") {
    last.text += delta;
    last.status = "running";
    return;
  }
  parts.push({ type: "reasoning", text: delta, status: "running" });
}

function completeRunningParts(parts: AgentChatPart[]) {
  for (const part of parts) {
    if (part.type === "reasoning") part.status = "complete";
    if (part.type === "text") part.status = "complete";
    if (part.type === "tool" && part.status === "running") part.status = "complete";
    if (part.type === "approval" && part.status === "pending") part.status = "resolved";
    if (part.type === "clarify" && part.status === "pending") part.status = "resolved";
    if (part.type === "sudo" && part.status === "pending") part.status = "resolved";
    if (part.type === "secret" && part.status === "pending") part.status = "resolved";
  }
}

/** (fork) What a live tool frame adds to its call's code row (lot C2.1). */
function liveToolRaw(
  type: string,
  tool: string,
  payload: Record<string, unknown> | undefined,
  text: string,
): ToolCallSource | undefined {
  if (type === "tool.start") return { tool, start: payload ?? {} };
  if (type === "tool.complete") return { tool, complete: payload ?? {} };
  if (type === "tool.progress" && text) return { progress: text };
  return undefined;
}

function upsertToolPart(
  parts: AgentChatPart[],
  next: Pick<AgentChatToolPart, "id" | "name" | "text" | "status" | "raw">,
) {
  const existing = parts.find(
    (part): part is AgentChatToolPart =>
      part.type === "tool" &&
      (part.id === next.id || (!next.id && part.name === next.name && part.status === "running")),
  );
  if (existing) {
    existing.name = next.name && next.name !== "Tool" ? next.name : existing.name;
    existing.status = next.status;
    if (next.text && next.text !== existing.text) {
      existing.text = appendLogText(existing.text, next.text);
    }
    if (next.raw) existing.raw = mergeToolRaw(existing.raw, next.raw);
    return;
  }
  parts.push({
    type: "tool",
    id: next.id,
    name: next.name,
    text: next.text,
    status: next.status,
    ...(next.raw ? { raw: next.raw } : {}),
  });
}

function mergeToolRaw(current: ToolCallSource | undefined, next: ToolCallSource): ToolCallSource {
  const merged: ToolCallSource = { ...current };
  for (const [key, value] of Object.entries(next) as [keyof ToolCallSource, unknown][]) {
    if (value !== undefined) (merged as Record<string, unknown>)[key] = value;
  }
  return merged;
}

function upsertApprovalPart(
  parts: AgentChatPart[],
  next: Pick<
    AgentChatApprovalPart,
    "id" | "command" | "description" | "allowPermanent" | "status"
  > &
    Partial<Pick<AgentChatApprovalPart, "choice" | "sessionId">>,
) {
  const existing = parts.find(
    (part): part is AgentChatApprovalPart => part.type === "approval" && part.id === next.id,
  );
  if (existing) {
    existing.command = next.command || existing.command;
    existing.description = next.description || existing.description;
    existing.sessionId = next.sessionId || existing.sessionId;
    existing.allowPermanent = next.allowPermanent;
    existing.choice = next.choice ?? existing.choice;
    existing.status = next.status;
    return;
  }
  parts.push({
    type: "approval",
    id: next.id,
    sessionId: next.sessionId,
    command: next.command,
    description: next.description,
    allowPermanent: next.allowPermanent,
    choice: next.choice,
    status: next.status,
  });
}

function upsertClarifyPart(
  parts: AgentChatPart[],
  next: Pick<AgentChatClarifyPart, "id" | "question" | "choices" | "status"> &
    Partial<Pick<AgentChatClarifyPart, "answer" | "sessionId">>,
) {
  const existing = parts.find(
    (part): part is AgentChatClarifyPart => part.type === "clarify" && part.id === next.id,
  );
  if (existing) {
    existing.question = next.question || existing.question;
    existing.choices = next.choices.length ? next.choices : existing.choices;
    existing.answer = next.answer ?? existing.answer;
    existing.sessionId = next.sessionId || existing.sessionId;
    existing.status = next.status;
    return;
  }
  parts.push({
    type: "clarify",
    id: next.id,
    sessionId: next.sessionId,
    question: next.question,
    choices: next.choices,
    answer: next.answer,
    status: next.status,
  });
}

function upsertSudoPart(
  parts: AgentChatPart[],
  next: Pick<AgentChatSudoPart, "id" | "status"> &
    Partial<Pick<AgentChatSudoPart, "command" | "reason" | "mode" | "approved" | "sessionId">>,
) {
  const existing = parts.find(
    (part): part is AgentChatSudoPart => part.type === "sudo" && part.id === next.id,
  );
  if (existing) {
    existing.command = next.command ?? existing.command;
    existing.reason = next.reason ?? existing.reason;
    existing.mode = next.mode ?? existing.mode;
    existing.approved = next.approved ?? existing.approved;
    existing.sessionId = next.sessionId || existing.sessionId;
    existing.status = next.status;
    return;
  }
  parts.push({
    type: "sudo",
    id: next.id,
    sessionId: next.sessionId,
    command: next.command,
    reason: next.reason,
    mode: next.mode,
    approved: next.approved,
    status: next.status,
  });
}

function upsertSecretPart(
  parts: AgentChatPart[],
  next: Pick<AgentChatSecretPart, "id" | "status"> &
    Partial<Pick<AgentChatSecretPart, "keyName" | "reason" | "sessionId">>,
) {
  const existing = parts.find(
    (part): part is AgentChatSecretPart => part.type === "secret" && part.id === next.id,
  );
  if (existing) {
    existing.keyName = next.keyName ?? existing.keyName;
    existing.reason = next.reason ?? existing.reason;
    existing.sessionId = next.sessionId || existing.sessionId;
    existing.status = next.status;
    return;
  }
  parts.push({
    type: "secret",
    id: next.id,
    sessionId: next.sessionId,
    keyName: next.keyName,
    reason: next.reason,
    status: next.status,
  });
}

export function eventText(event: HermesGatewayEvent) {
  const payload = event.payload as Record<string, unknown> | undefined;
  if (!payload) return "";
  for (const key of [
    "text",
    "delta",
    "message",
    "summary",
    "status",
    "content",
    "output",
    "result",
    "command",
  ]) {
    const value = stringValue(
      payload[key],
      key === "text" || key === "delta" || key === "message" || key === "content",
    );
    if (value) return value;
  }
  return "";
}

// Streaming deltas must be appended verbatim — including whitespace-only
// chunks — so this intentionally bypasses the trimming in `stringValue`.
function deltaEventText(event: HermesGatewayEvent) {
  const payload = event.payload as Record<string, unknown> | undefined;
  if (!payload) return "";
  for (const key of ["text", "delta", "message", "content"]) {
    const value = payload[key];
    if (typeof value === "string" && value) return value;
  }
  return "";
}

function liveEventMessageId(event: HermesGatewayEvent): string | undefined {
  const payload = event.payload as Record<string, unknown> | undefined;
  const id = payload?.message_id;
  return typeof id === "string" && id ? id : undefined;
}

/** Bounded per-session live-event tail. Matches the historical `.slice(-200)`. */
export const HERMES_LIVE_EVENT_LIMIT = 200;

/**
 * Append a live gateway event to the bounded per-session tail, compacting a run
 * of streamed deltas for the same message into a single accumulated event
 * first.
 *
 * A long streamed assistant reply emits hundreds of `message.delta` frames.
 * Storing each one and then keeping only the last `HERMES_LIVE_EVENT_LIMIT`
 * events evicts the reply's own opening chunks (and its `message.start`), so the
 * rendered turn loses its prefix until the terminal `message.complete` arrives.
 * Consecutive deltas are one logical append-only value, so folding them keeps
 * the whole streamed message as one event that can never evict itself. Frames of
 * a different kind (a tool step, thinking) break the run, matching the renderer,
 * which only concatenates consecutive deltas onto the current assistant turn.
 * Reasoning deltas are folded the same way, for the same reason.
 *
 * The runtime this app ships (Hermes 0.19, `_stream` in `tui_gateway/server.py`)
 * sends `{ text }` plus an optional `rendered` preview and NO message id, so
 * two deltas merge when they carry the same id or when neither carries one. A
 * frame that names its message never merges with one that does not. The merged
 * frame keeps the key the renderer reads first and drops `rendered`: nothing
 * reads it, and on a merged frame it would describe only the last chunk.
 */
export function appendLiveHermesEvent(
  events: LiveHermesEvent[],
  event: LiveHermesEvent,
): LiveHermesEvent[] {
  const previous = events.at(-1);
  // Never across two turns or two connections, nor into the text a
  // reconnection gave back (it reads as one, live-turn-ledger.ts).
  if (
    previous &&
    isCompactableDelta(event) &&
    previous.type === event.type &&
    previous.session_id === event.session_id &&
    previous.turn === event.turn &&
    previous.epoch === event.epoch &&
    (previous.payload as Record<string, unknown> | undefined)?.inflight !== true &&
    liveEventMessageId(previous) === liveEventMessageId(event)
  ) {
    const {
      text: _text,
      delta: _delta,
      message: _message,
      content: _content,
      rendered: _rendered,
      ...rest
    } = (event.payload ?? {}) as Record<string, unknown>;
    const key = hasStringText(previous) ? "text" : "delta";
    const merged: LiveHermesEvent = {
      ...event,
      payload: { ...rest, [key]: deltaEventText(previous) + deltaEventText(event) },
      // Keep the opening frame's timestamp so the turn's start time is stable,
      // and its place in the protocol (where the turn first showed text).
      receivedAt: previous.receivedAt,
      ...(previous.seq !== undefined ? { seq: previous.seq } : {}),
    };
    return [...events.slice(0, -1), merged];
  }
  return [...events, event].slice(-HERMES_LIVE_EVENT_LIMIT);
}

// Frames that end the session's TURN. Deliberately excludes `background.*`: a
// background process finishing is the opposite of an ending — the gateway's
// notification poller chains a fresh agent turn with that process's output, so
// treating it as terminal ended the run and dropped the live subscription at
// the exact moment the agent was about to pick the work back up, and the
// chained turn then streamed to nobody (see ADR-0016 addendum).
export function isTerminalHermesEvent(type: string) {
  const normalized = type.toLowerCase();
  return (
    normalized === "error" ||
    normalized === "message.complete" ||
    normalized === "message.completed" ||
    normalized === "turn.complete" ||
    normalized === "turn.completed" ||
    normalized === "session.complete" ||
    normalized === "session.completed"
  );
}

/**
 * The live `error` frames that still describe the session's current turn: those
 * no user message (stored or pending) is newer than. A failure Hermes never
 * stores has only its live frame to show it, so it must survive the buffer
 * being dropped once the stored transcript catches up. But a failure from a turn
 * the user has since moved on from is not the current turn's: kept forever, it
 * resurfaced under every later prompt and marked every later run as failed.
 */
export function currentTurnLiveErrors(
  events: LiveHermesEvent[],
  messages: HermesSessionMessage[],
): LiveHermesEvent[] {
  const latestUserAt = latestUserMessageTimeMs(messages);
  return events.filter((event) => {
    if (event.type !== "error") return false;
    if (latestUserAt === undefined) return true;
    const receivedAt = Date.parse(event.receivedAt);
    return !(latestUserAt > receivedAt);
  });
}

/** Puts frames back in front of a session's buffer, skipping any it still
 * holds. A send clears the finished turn's failure; when the send is rejected,
 * that failure is the latest turn's again and has no other record. */
export function withRestoredLiveEvents(
  events: LiveHermesEvent[],
  restored: LiveHermesEvent[],
): LiveHermesEvent[] {
  const missing = restored.filter((event) => !events.includes(event));
  return missing.length ? [...missing, ...events] : events;
}

function latestUserMessageTimeMs(messages: HermesSessionMessage[]) {
  let latest: number | undefined;
  for (const message of messages) {
    if (message.role !== "user") continue;
    const at = messageTimeMs(message);
    if (at !== undefined && (latest === undefined || at > latest)) latest = at;
  }
  return latest;
}

// Hermes stores epoch seconds (sometimes milliseconds); pending messages carry
// ISO strings.
function messageTimeMs(message: HermesSessionMessage) {
  const raw = message.timestamp ?? message.created_at;
  if (typeof raw === "number" && Number.isFinite(raw)) {
    return raw > 0 && raw < 10_000_000_000 ? raw * 1000 : raw;
  }
  if (typeof raw === "string" && raw.trim()) {
    const parsed = Date.parse(raw);
    return Number.isNaN(parsed) ? undefined : parsed;
  }
  return undefined;
}

function isCompactableDelta(event: HermesGatewayEvent) {
  return (
    event.type === "message.delta" ||
    event.type === "thinking.delta" ||
    event.type === "reasoning.delta"
  );
}

function hasStringText(event: HermesGatewayEvent) {
  const payload = event.payload as Record<string, unknown> | undefined;
  return typeof payload?.text === "string";
}

function messageTimestamp(message: HermesSessionMessage) {
  return timestampString(message.timestamp ?? message.created_at);
}

function parseToolCalls(value: unknown) {
  const parsed = typeof value === "string" ? safeJsonParse(value) : value;
  const calls = Array.isArray(parsed) ? parsed : parsed ? [parsed] : [];
  return calls.flatMap((call, index) => {
    if (!call || typeof call !== "object") return [];
    const record = call as Record<string, unknown>;
    const functionRecord =
      record.function && typeof record.function === "object"
        ? (record.function as Record<string, unknown>)
        : undefined;
    const id =
      stringValue(record.id) ??
      stringValue(record.call_id) ??
      stringValue(record.tool_call_id) ??
      `tool:${index}`;
    const name =
      stringValue(record.name) ??
      stringValue(functionRecord?.name) ??
      stringValue(record.tool_name) ??
      "Tool";
    const args = functionRecord?.arguments ?? record.arguments ?? record.args;
    return [{ id, name, arguments: args }];
  });
}

function safeJsonParse(value: string) {
  try {
    return JSON.parse(value);
  } catch {
    return undefined;
  }
}

function resolveHermesMessageText(message: HermesSessionMessage) {
  return (
    textFromHermesContent(message.content) ??
    textFromHermesContent(message.text) ??
    textFromHermesContent(message.context) ??
    stringValue(message.name, true) ??
    ""
  );
}

function displayContentForHermesMessage(message: HermesSessionMessage) {
  const content = resolveHermesMessageText(message);
  if (message.role !== "user") return content.trim();
  // Scheduled runs lead with the cron delivery preamble; show the routine's
  // own instructions, not the machine scaffolding.
  return displayedUserPromptText(
    stripImageAnalysisFailureNotice(stripScheduledRunPreamble(stripHermesContextMarkers(content))),
  );
}

function displayedUserPromptText(content: string) {
  let text = content;
  for (let index = 0; index < 3; index += 1) {
    const next = displayedUserMessageText(displayedSkillInvocationText(text));
    if (next === text) return text;
    text = next;
  }
  return text;
}

/** A prompt's words as the person typed them, from the text submitted or
 * stored (context blocks and the send path's scaffolding removed). */
export function visiblePromptText(content: string): string {
  return displayedComposerUserMessageText(stripHermesContextMarkers(content));
}

// Hermes 0.19's context references (`REFERENCE_PATTERN`,
// agent/context_references.py). When a prompt has any, Hermes takes the
// tokens out of the whole text, folds every run of blanks to one space, and
// puts what they name in an "Attached Context" block.
const HERMES_CONTEXT_REFERENCE =
  /(?<![\p{L}\p{N}_/])@(?:(?:diff|staged)(?![\p{L}\p{N}_])|(?:file|folder|git|url):(?:(?:`[^`\n]+`|"[^"\n]+"|'[^'\n]+')(?::\d+(?:-\d+)?)?|\S+))/gu;
// What Hermes 0.19 puts before a prompt it reads an image for in text mode
// (`_enrich_with_attached_images`, tui_gateway/server.py).
const HERMES_ATTACHED_IMAGES =
  /^\s*(?:\[The user attached an image(?::[\s\S]*?| but analysis failed\.)\]\n\[You can examine it with vision_analyze using image_url: [^\n]*\]\s*)+/;
// What Hermes 0.19 stores after a prompt it sends with images in native mode
// (the mode this app sets for a model that sees): `build_native_content_parts`
// (agent/image_routing.py) adds one "[Image attached at: <path>]" (or
// "[Image attached: <url>]") line per image after a blank line, and
// `_flush_messages_to_session_db` (run_agent.py) stores the parts as their
// texts joined by a line break, "[screenshot]" for each image.
const HERMES_NATIVE_IMAGE_HINTS =
  /\n\n\[Image attached(?: at)?: [^\n]*\](?:\n\[Image attached(?: at)?: [^\n]*\])*(?:\n\[screenshot\])*\s*$/;

/** A stored prompt without the image hints Hermes 0.19 adds in native mode. */
export function withoutNativeImageHints(content: string): string {
  return content.replace(HERMES_NATIVE_IMAGE_HINTS, "");
}

/** `_remove_reference_tokens`, done to a text as Hermes does it, and again
 * until nothing is left to take out: a token Hermes took out can bring two
 * pieces together into one it did not see, and both sides must end alike. */
function withoutContextReferences(content: string): string {
  let current = content;
  for (let pass = 0; pass < 8; pass += 1) {
    const text = current.replace(HERMES_CONTEXT_REFERENCE, "");
    if (text === current) return current;
    current = text
      .replace(/\s{2,}/g, " ")
      .replace(/\s+([,.;:!?])/g, "$1")
      .trim();
  }
  return current;
}

/**
 * A prompt's words, the same whichever side they come from: the text this
 * app sent or the prompt Hermes 0.19 stored from it. It takes off only what
 * one side carries: what Hermes adds or rewrites in the copy it stores (its
 * context references, taken out of the whole text as `_remove_reference_tokens`
 * does, and the "Attached Context" or warnings it adds; an image's
 * description in text mode or its hints in native mode) and what the app
 * submits beyond what it keeps as the turn's words (a skill's instructions,
 * an issue report's wrapper, a model's image notice). The attachment and
 * mention blocks the app sends are stored as sent, so they stay, and so do
 * the person's own words and punctuation. Spacing, case and accents are set
 * aside. The live turns' words guard, placing a turn by its words, the
 * ledger and the retiring of a sent bubble compare prompts through this one
 * function.
 */
export function promptWords(content: string): string {
  const stored = withoutNativeImageHints(content.replace(HERMES_ATTACHED_IMAGES, ""));
  return displayedUserPromptText(stripHermesContextMarkers(withoutContextReferences(stored)))
    .replace(/\s+/g, " ")
    .trim()
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLowerCase();
}

export function displayedComposerUserMessageText(content: string): string {
  // The mention block is scaffolding the send path appends, exactly like the
  // attachment block: the user typed "@report.md", not a list of paths.
  return stripMentionPromptBlock(
    stripAttachmentPromptBlock(
      displayedUserPromptText(
        stripImageAnalysisFailureNotice(withoutNativeImageHints(content.trimEnd())),
      ),
    ),
  );
}

function stripImageAnalysisFailureNotice(content: string): string {
  return content.replace(
    /^\s*(?:\[[^\]]*(?:attached an image but analysis failed|vision_analyze)[^\]]*\]\s*)+/i,
    "",
  );
}

// The workspace name is matched loosely, not pinned to the current product
// name: transcripts persisted before the rebrand say "June workspace", and
// pinning either spelling would leave the other's scaffolding visible in the
// user bubble.
function stripAttachmentPromptBlock(content: string): string {
  return content
    .replace(
      /\n+Attached files copied into the .+ workspace:\n[\s\S]*?\n+Use these file paths when inspecting or operating on the files\.\s*$/i,
      "",
    )
    .trim();
}

function isScheduledRunMessage(message: HermesSessionMessage) {
  return message.role === "user" && isScheduledRunPreamble(resolveHermesMessageText(message));
}

/** The `user` message Hermes writes when it wakes the agent with a background
 * process's output is not something the user sent — it renders as a process
 * row instead of a bubble. */
function processNoticePartForHermesMessage(
  message: HermesSessionMessage,
): AgentChatProcessPart | undefined {
  if (message.role !== "user") return undefined;
  const notice = parseHermesProcessNotice(resolveHermesMessageText(message));
  return notice ? { type: "process", ...notice } : undefined;
}

/** True when the turn is a machine notification rather than a message the user
 * wrote — the transcript's user-prompt affordances (edit, retry) must skip it. */
export function isProcessNoticeTurn(turn: AgentChatTurn) {
  return turn.parts.length > 0 && turn.parts.every((part) => part.type === "process");
}

function contextCompactionPartForHermesContent(content: string): AgentChatContextPart | undefined {
  const text = content.trim();
  if (!isHermesContextCompactionSummary(text)) return undefined;
  const detail = stripContextSummaryEndMarker(text);
  return {
    type: "context",
    text: detail,
    preview: contextCompactionPreview(detail),
    status: "complete",
  };
}

function isHermesContextCompactionSummary(value: string) {
  const text = value.trimStart();
  return text.startsWith("[CONTEXT COMPACTION") || text.startsWith("[CONTEXT SUMMARY]:");
}

function stripContextSummaryEndMarker(value: string) {
  return value.replace(/\n*--- END OF CONTEXT SUMMARY[\s\S]*$/m, "").trim();
}

function contextCompactionPreview(value: string) {
  return value.toLowerCase().includes("deterministic fallback")
    ? "Earlier turns were compacted; fallback summary generated without the LLM summarizer."
    : "Earlier turns were compacted into a reference summary.";
}

export function textFromHermesContent(value: unknown, depth = 0): string | undefined {
  if (value === null || value === undefined || depth > 4) return undefined;
  if (typeof value === "string") {
    if (!value.trim()) return undefined;
    const parsed = parseLikelyJsonContent(value);
    if (parsed !== undefined) {
      const parsedText = textFromHermesContent(parsed, depth + 1);
      if (parsedText?.trim()) return parsedText;
    }
    return value;
  }
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  if (Array.isArray(value)) {
    const text = value.map((item) => textFromHermesContent(item, depth + 1) ?? "").join("");
    return text.trim() ? text : undefined;
  }
  if (typeof value === "object") {
    const record = value as Record<string, unknown>;
    for (const key of ["text", "output_text", "content", "message", "delta", "summary"]) {
      const text = textFromHermesContent(record[key], depth + 1);
      if (text?.trim()) return text;
    }
    return stringifyObject(value) || undefined;
  }
  return undefined;
}

function parseLikelyJsonContent(value: string) {
  const trimmed = value.trim();
  if (!trimmed.startsWith("{") && !trimmed.startsWith("[")) return undefined;
  return safeJsonParse(trimmed);
}

function stripHermesContextMarkers(value: string) {
  const withoutWarnings = value.replace(/\n*--- Context Warnings ---[\s\S]*$/m, "");
  const marker = withoutWarnings.search(/\n*--- Attached Context ---/m);
  const visible = marker >= 0 ? withoutWarnings.slice(0, marker) : withoutWarnings;
  return visible.trim();
}

function stringifyObject(value: unknown) {
  if (typeof value === "string") return value;
  if (!value || typeof value !== "object") return "";
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return "";
  }
}

export function toolEventKey(event: HermesGatewayEvent) {
  const payload = event.payload as Record<string, unknown> | undefined;
  return (
    stringValue(payload?.tool_id) ??
    stringValue(payload?.id) ??
    stringValue(payload?.call_id) ??
    stringValue(payload?.tool_call_id) ??
    stringValue(payload?.name) ??
    `tool:${event.type}:${(event as LiveHermesEvent).receivedAt}`
  );
}

function isClarifyToolEvent(event: HermesGatewayEvent) {
  const payload = event.payload as Record<string, unknown> | undefined;
  const name =
    stringValue(payload?.name) ?? stringValue(payload?.tool_name) ?? stringValue(payload?.tool);
  return name?.toLowerCase() === "clarify";
}

function completePendingClarifyParts(parts: AgentChatPart[]) {
  const pending = [...parts]
    .reverse()
    .find(
      (part): part is AgentChatClarifyPart => part.type === "clarify" && part.status === "pending",
    );
  if (pending) pending.status = "resolved";
}

function toolEventStatus(event: HermesGatewayEvent): AgentChatToolPart["status"] {
  if (event.type.includes("complete")) return "complete";
  if (event.type.includes("error") || event.type.includes("fail")) return "failed";
  return "running";
}

function toolStatus(status: AgentToolEventStatus): AgentChatToolPart["status"] {
  if (status === "completed") return "complete";
  if (status === "failed" || status === "blocked") return "failed";
  return "running";
}

function partText(part: AgentChatPart) {
  if (part.type === "tool") return part.text;
  if (part.type === "approval") return part.command || part.description;
  if (part.type === "clarify") return [part.question, part.answer ?? ""].join(" ");
  // A sudo/secret card is meaningful even with no extra text — its presence
  // blocks the turn — so report a non-empty marker so the turn isn't filtered
  // out as empty. The secret value is never part of this (it never reaches a
  // part), so nothing sensitive is reported here.
  if (part.type === "sudo") return [part.command ?? "", part.reason ?? "", "sudo"].join(" ");
  if (part.type === "secret") return [part.keyName ?? "", part.reason ?? "", "secret"].join(" ");
  if (part.type === "context") return part.preview || part.text;
  // A process notification's label carries the row; the detail is the raw
  // notification. Reporting the label keeps the turn from being filtered out as
  // empty even when the process printed nothing.
  if (part.type === "process") return part.label || part.detail;
  // A generated image is meaningful even though it has no body text — report the
  // prompt so the turn isn't filtered out as empty and a copy reads sensibly.
  if (part.type === "image") return part.prompt;
  return part.text;
}

function approvalChoiceValue(value: unknown): AgentApprovalChoice | undefined {
  if (value === "once" || value === "session" || value === "always" || value === "deny") {
    return value;
  }
  return undefined;
}

function appendLogText(current: string, next: string) {
  if (!next.trim()) return current;
  if (!current) return next;
  if (current.endsWith(next)) return current;
  const separator = /\n$/.test(current) || /^\s/.test(next) || /^[.,!?;:]/.test(next) ? "" : "\n";
  return `${current}${separator}${next}`;
}

function stringArrayValue(value: unknown) {
  return Array.isArray(value)
    ? value.filter((item): item is string => typeof item === "string")
    : [];
}

export function stringValue(value: unknown, preserveWhitespace = false) {
  if (typeof value === "string") {
    if (!value.trim()) return undefined;
    return preserveWhitespace ? value : value.trim();
  }
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return undefined;
}

function timestampString(value: unknown) {
  if (typeof value === "string" && value.trim()) return value;
  if (typeof value === "number" && Number.isFinite(value)) {
    const milliseconds = value > 0 && value < 10_000_000_000 ? value * 1000 : value;
    return new Date(milliseconds).toISOString();
  }
  if (value instanceof Date && !Number.isNaN(value.getTime())) {
    return value.toISOString();
  }
  return new Date().toISOString();
}
