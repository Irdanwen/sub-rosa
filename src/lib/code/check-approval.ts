// What the person reads when the agent asks to run one of the folder's
// checks, or to let a formatter that is the project's own code format its
// edits (lots C1.3 and C1.5, ADR-0125 addendum). The runtime's `subrosa_code`
// plugin sends a short code followed by the details as JSON; this turns it
// into a sentence in the person's language. Any other description is left
// as the runtime wrote it.
//
// It also keeps the person's "always" for good: the window relays that
// answer to the runtime itself, so it is the one place that knows the
// person gave it. The rule goes to the app's own registry (`code_trust_confirm`,
// a file outside the runtime's jail), never to the runtime's config.

import { invoke } from "@tauri-apps/api/core";
import { runtimeSessionUnrestricted } from "../agent-session-modes";
import { t } from "../i18n";
import { RULE_APPROVAL_TARGET } from "./rule-approval";

/** The prefix the plugin's approval descriptions start with
 * (`APPROVAL_CODE` in `src-tauri/src/hermes/subrosa_code.py`). */
export const CHECK_APPROVAL_CODE = "subrosa-check-approval ";

/** The rules an "always" is kept for (`code::checks::trust`). */
const CHECK_RULE = /^plugin_rule:subrosa_(checks|format):[0-9a-f]{16}$/;

type CheckOrigin = {
  code?: unknown;
  name?: unknown;
  detail?: unknown;
  body?: unknown;
  partial?: unknown;
  marked?: unknown;
  cut?: unknown;
  unresolved?: unknown;
};

type CheckApproval = {
  kind?: unknown;
  id?: unknown;
  command?: unknown;
  source?: unknown;
  origin?: CheckOrigin;
  folder?: unknown;
  fingerprint?: unknown;
};

function parseDetails(description: string): CheckApproval | null {
  if (!description.startsWith(CHECK_APPROVAL_CODE)) return null;
  try {
    const parsed: unknown = JSON.parse(description.slice(CHECK_APPROVAL_CODE.length));
    return parsed && typeof parsed === "object" ? (parsed as CheckApproval) : {};
  } catch {
    return {};
  }
}

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

/** Whether a confirmation of this check may be kept for good: not when
 * the recipe Make runs did not fit on the card, nor when an include could
 * not be followed (`Origin::keepable` in `code::checks::detect`). */
function keepable(origin: CheckOrigin | undefined): boolean {
  return origin?.cut !== true && origin?.unresolved !== true;
}

/** Why a check is confirmed each time, when it is. */
function unkeptText(origin: CheckOrigin | undefined): string {
  if (origin?.cut === true) {
    return ` ${t("The recipe Make runs is too long to show in full here, so this check cannot be confirmed for good: confirm it each time.")}`;
  }
  if (origin?.unresolved === true) {
    return ` ${t("Sub Rosa cannot follow every file this Makefile includes, so this check cannot be confirmed for good: confirm it each time.")}`;
  }
  return "";
}

/** Whether the approval the runtime asks for may offer "always": every
 * approval but a check whose confirmation cannot be kept for good. */
export function checkApprovalAllowsAlways(description: unknown): boolean {
  if (typeof description !== "string") return true;
  const details = parseDetails(description);
  return details === null || keepable(details.origin);
}

/** Where a check comes from, in the person's language. */
export function checkOriginText(origin: CheckOrigin | undefined, fallback: string): string {
  const name = text(origin?.name);
  const detail = text(origin?.detail);
  switch (origin?.code) {
    case "package_script":
      return t("the package.json script {name}: {detail}", { name, detail });
    case "make_target": {
      // Always an excerpt: Make reads the whole Makefile (later rules for
      // the same target, variables, `$(shell ...)` at load, SHELL, included
      // and loaded files), so what it runs can be more than what is shown.
      const recipe = text(origin?.body);
      if (!recipe) {
        return `${t("the {name} target of {detail}", { name, detail })} ${t("What it runs is decided by the whole Makefile, its variables and its included rules.")}${unkeptText(origin)}`;
      }
      const shown = t("the {name} target of {detail}, an excerpt of whose rules reads: {recipe}", {
        name,
        detail,
        recipe,
      });
      const marked =
        origin?.marked === true ? ` ${t("The recipe Make runs is marked with >.")}` : "";
      return `${shown}${marked} ${t("Make can run more than this excerpt: the whole Makefile, its variables and its included rules.")}${unkeptText(origin)}`;
    }
    case "cargo":
      return t("the project's Cargo.toml");
    case "pytest_config":
      return t("pytest, configured in {detail}", { detail });
    case "pytest_files":
      return t("pytest, for the test files in {detail}", { detail });
    case "go":
      return t("the project's go.mod");
    case "project_formatter":
      return t("{name} from the project's own files: {detail}", { name, detail });
    default:
      return fallback;
  }
}

/** The description to show for an approval the runtime asks for. */
export function checkApprovalDescription(description: string): string {
  const details = parseDetails(description);
  if (details === null) {
    return description;
  }
  const vars = {
    id: text(details.id),
    command: text(details.command),
    source: checkOriginText(details.origin, text(details.source)),
    folder: text(details.folder),
  };
  if (!vars.id || !vars.command) {
    return t("The agent asks to run one of this folder's checks.");
  }
  if (details.kind === "format") {
    return t(
      "Let the project's own formatter format the agent's edits in {folder}. Confirming runs {command} once ({source}). Allow it always to keep it confirmed for this folder until its program or settings change.",
      vars,
    );
  }
  if (!keepable(details.origin)) {
    return t("Run this folder's {id} check: {command} ({source}), in {folder}.", vars);
  }
  return t(
    "Run this folder's {id} check: {command} ({source}), in {folder}. Allow it always to keep it confirmed for this folder until what defines it changes.",
    vars,
  );
}

/** What each pending check approval asked, by session and request id:
 * the runtime's rule (its `pattern_key`) and the card the person saw. */
const pending = new Map<string, { rule: string; details: CheckApproval }>();

function pendingKey(sessionId: string | undefined, requestId: string): string {
  return `${sessionId ?? ""}\u0000${requestId}`;
}

/** Notes an approval the runtime asks for, when it is a check's or a
 * project formatter's: its rule and the details its card shows. */
export function rememberCheckRule(
  sessionId: string | undefined,
  requestId: string,
  rule: unknown,
  description: unknown,
): void {
  if (typeof rule !== "string" || !CHECK_RULE.test(rule) || typeof description !== "string") {
    return;
  }
  const details = parseDetails(description);
  if (!details || !keepable(details.origin)) return;
  pending.set(pendingKey(sessionId, requestId), { rule, details });
  if (pending.size > 256) {
    const first = pending.keys().next().value;
    if (first !== undefined) pending.delete(first);
  }
}

/** The person answered `choice` to a request of `sessionId`: an "always" on
 * a check is kept in the app's registry, which checks the card against the
 * folder before keeping anything. A failure is thrown, for the window to
 * say. */
export async function keepCheckAnswer(
  sessionId: string | undefined,
  requestId: string,
  choice: string,
): Promise<void> {
  const key = pendingKey(sessionId, requestId);
  const asked = pending.get(key);
  if (!asked) return;
  pending.delete(key);
  if (choice !== "always") return;
  await invoke("code_trust_confirm", {
    rule: asked.rule,
    folder: text(asked.details.folder),
    kind: text(asked.details.kind),
    id: text(asked.details.id),
    command: text(asked.details.command),
    fingerprint: text(asked.details.fingerprint),
  });
}

/** A check's approval, under its own server or under `subrosa_code`. */
const CHECK_TOOL = /^<mcp_{1,2}subrosa_(checks|code)_{1,2}run_checks>/;

/** What "always" means for this approval, in this session's mode: for good
 * for a check (the app's registry); for anything else, until the agent
 * restarts (a sandboxed runtime cannot write its config, and the app
 * rewrites it at each start); in Full mode it also reaches the sandboxed
 * sessions until then, since both read the same config. */
export function approvalAlwaysNote(command: string, sessionId?: string): string {
  if (CHECK_TOOL.test(command)) {
    return t("Always keeps this folder's check confirmed for good.");
  }
  if (RULE_APPROVAL_TARGET.test(command)) {
    return t("Always keeps the rules shown above in your settings, as you left them.");
  }
  return runtimeSessionUnrestricted(sessionId)
    ? t("Always allows matching requests in every session until the agent restarts.")
    : t("Always allows matching requests until the agent restarts.");
}
