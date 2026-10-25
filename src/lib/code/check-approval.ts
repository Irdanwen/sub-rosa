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
import { t } from "../i18n";

/** The prefix the plugin's approval descriptions start with
 * (`APPROVAL_CODE` in `src-tauri/src/hermes/subrosa_code.py`). */
export const CHECK_APPROVAL_CODE = "subrosa-check-approval ";

/** The rules an "always" is kept for (`code::checks::trust`). */
const CHECK_RULE = /^plugin_rule:subrosa_(checks|format):[0-9a-f]{16}$/;

type CheckOrigin = { code?: unknown; name?: unknown; detail?: unknown };

type CheckApproval = {
  kind?: unknown;
  id?: unknown;
  command?: unknown;
  source?: unknown;
  origin?: CheckOrigin;
  folder?: unknown;
};

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

/** Where a check comes from, in the person's language. */
export function checkOriginText(origin: CheckOrigin | undefined, fallback: string): string {
  const name = text(origin?.name);
  const detail = text(origin?.detail);
  switch (origin?.code) {
    case "package_script":
      return t("the package.json script {name}: {detail}", { name, detail });
    case "make_target":
      return t("the {name} target of {detail}", { name, detail });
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
  if (!description.startsWith(CHECK_APPROVAL_CODE)) {
    return description;
  }
  let details: CheckApproval;
  try {
    const parsed: unknown = JSON.parse(description.slice(CHECK_APPROVAL_CODE.length));
    details = parsed && typeof parsed === "object" ? (parsed as CheckApproval) : {};
  } catch {
    details = {};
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
  return t(
    "Run this folder's {id} check: {command} ({source}), in {folder}. Allow it always to keep it confirmed for this folder until what defines it changes.",
    vars,
  );
}

/** The rule of each pending check approval, by request id, from the
 * runtime's `approval.request` (its `pattern_key`). */
const pendingRules = new Map<string, string>();

/** Notes the rule of an approval the runtime asks for, when it is a check's
 * or a project formatter's. */
export function rememberCheckRule(requestId: string, rule: unknown): void {
  if (typeof rule === "string" && CHECK_RULE.test(rule)) {
    pendingRules.set(requestId, rule);
    if (pendingRules.size > 256) {
      const first = pendingRules.keys().next().value;
      if (first !== undefined) pendingRules.delete(first);
    }
  }
}

/** The person answered `choice` to `requestId`: an "always" on a check is
 * kept in the app's registry, so it holds after the runtime restarts. */
export async function keepCheckAnswer(requestId: string, choice: string): Promise<void> {
  const rule = pendingRules.get(requestId);
  if (!rule) return;
  pendingRules.delete(requestId);
  if (choice !== "always") return;
  await invoke("code_trust_confirm", { rule });
}

/** What "always" means for this approval: for good for a check, until the
 * agent restarts for anything else (the runtime cannot write its config). */
export function approvalAlwaysNote(command: string): string {
  return command.startsWith("<mcp__subrosa_checks__") || command.startsWith("<mcp_subrosa_checks_")
    ? t("Always keeps this folder's check confirmed for good.")
    : t("Always allows matching requests until the agent restarts.");
}
