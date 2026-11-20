// What the person reads when a code rule asks before a call (lot C3.1,
// ADR-0126). The runtime's `subrosa_code` plugin sends a short code followed
// by the card as JSON; this turns it into sentences in the person's
// language. Any other description is left to the other readers.
//
// "Always" on such a card keeps the rules the card proposes, as the person
// edited them, in the person's settings (`code_rules_keep`, a file outside
// the runtime's jail). "This session" keeps them, or the exact request when
// the card proposes none, for the session that asked, in the app only. The
// runtime itself is told "once" for both: the next request a kept rule
// covers is allowed by the rule, never by the runtime's memory of an
// answer, so an edited rule means exactly what the person left on the
// card (ADR-0126, third addendum).

import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";

/// Where the closed list of default passwords that are never kept is
/// written (ADR-0126, addendum of 2026-11-12).
const DEFAULT_PASSWORDS_ADR =
  "https://github.com/Irdanwen/sub-rosa/blob/main/docs/adr/0126-code-rules-judge-each-command-and-ask-what-they-cannot-read.md";

/** The prefix the plugin's rule approvals start with
 * (`RULE_APPROVAL_CODE` in `src-tauri/src/hermes/subrosa_code.py`). */
export const RULE_APPROVAL_CODE = "subrosa-rule-approval ";

/** The runtime's key for a rule approval. */
const RULE_KEY = /^plugin_rule:subrosa_rule:[0-9a-f]{16}$/;

export type RuleProposal = { tool: string; pattern: string; subject: string };

type Reason = { code?: unknown; detail?: unknown; rule?: unknown; source?: unknown };
type Judged = { text?: unknown; action?: unknown; reasons?: unknown };
type RuleCard = {
  tool?: unknown;
  command?: unknown;
  subcommands?: unknown;
  proposals?: unknown;
  keepable?: unknown;
  session?: unknown;
  card_id?: unknown;
  sandboxed?: unknown;
  project_rules?: unknown;
  project_rules_read?: unknown;
  untrusted?: unknown;
  offer_trust?: unknown;
  set_aside?: unknown;
  secrets?: unknown;
  possible_secrets?: unknown;
  possible_count?: unknown;
  secrets_unknown?: unknown;
  kernel?: unknown;
  model?: unknown;
  /** Auto handed this call to the person (lot C8.1): why, in a sentence. */
  auto?: unknown;
  /** An edit of a check the run's sandbox locks (lot C8.1): the file, and
   * the app's ticket to lift the lock for this run. */
  unlock?: unknown;
};

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function parseCard(description: unknown): RuleCard | null {
  if (typeof description !== "string" || !description.startsWith(RULE_APPROVAL_CODE)) {
    return null;
  }
  try {
    const parsed: unknown = JSON.parse(description.slice(RULE_APPROVAL_CODE.length));
    return parsed && typeof parsed === "object" ? (parsed as RuleCard) : {};
  } catch {
    return {};
  }
}

function proposalsOf(card: RuleCard): RuleProposal[] {
  if (!Array.isArray(card.proposals)) return [];
  return card.proposals
    .map((raw: unknown) => {
      const item = (raw ?? {}) as Record<string, unknown>;
      return { tool: text(item.tool), pattern: text(item.pattern), subject: text(item.subject) };
    })
    .filter((proposal) => proposal.tool && proposal.pattern);
}

function keepable(card: RuleCard): boolean {
  return card.keepable === true && proposalsOf(card).length > 0;
}

/** Why one command was asked about, in a sentence. */
export function ruleReasonText(reason: Reason, command: string): string {
  const detail = text(reason.detail);
  switch (reason.code) {
    case "no_rule":
      return t("No rule covers {command} yet.", { command: command || detail });
    case "rule":
      return reason.source === "person"
        ? t("Your rule {rule} asks first for {command}.", { rule: text(reason.rule), command })
        : t("Sub Rosa asks first for {command}.", { command: command || detail });
    case "external_directory":
      return t("{path} is outside this project.", { path: detail });
    case "secret_read":
      return reason.source === "person"
        ? t("Your rule {rule} asks first before reading {path}, which may hold secrets.", {
            rule: text(reason.rule),
            path: detail,
          })
        : t("{path} may hold secrets, such as passwords, keys or tokens.", { path: detail });
    case "secret_possible":
      return t(
        "It may read files Sub Rosa cannot name, and this project holds files that may hold secrets: {files}.",
        { files: detail },
      );
    case "secret_kernel":
      return t(
        "{path} may hold secrets, and the sandbox does not let commands read it. A test or a server that loads it fails for the same reason. To let them, name the file in a rule in Settings, which makes it readable to every program and every model.",
        { path: detail },
      );
    case "session_store":
      return t(
        "It may read the agent's own record of conversations, where a conversation that received a file that may hold secrets is kept.",
      );
    case "secret_unknown":
      return t(
        "Sub Rosa has not finished listing this project's files that may hold secrets, so it may read one.",
      );
    case "secret_tree_unknown":
      return t(
        "{path} holds more files than Sub Rosa reads, so it cannot tell whether one holds secrets.",
        {
          path: detail,
        },
      );
    case "unresolved_path":
      return t("Sub Rosa cannot tell where {word} points before the command runs.", {
        word: detail,
      });
    case "agent_config":
      return t(
        "{path} is read or run by an agent or a tool of yours on its own, the next time it opens this folder.",
        { path: detail },
      );
    case "protected_path":
      return t(
        "{path} is the project folder itself or its history (.git), which the timeline cannot undo.",
        { path: detail },
      );
    case "eval":
      return t("It runs text as a command (eval), which no rule can check.");
    case "shell_dynamic":
      return t("A shell runs a script that is only known when the command runs.");
    case "shell_stdin":
      return t("A shell reads its commands from its input, which no rule can check.");
    case "source":
      return t("It runs the commands of another file (source).");
    case "alias":
      return t("It defines an alias, which changes what later commands run.");
    case "function":
      return t("It defines a function, which no rule can check.");
    case "trap":
    case "builtin_change":
    case "set_option":
      return t("It changes how the shell runs later commands.");
    case "computed_name":
      return t("The program it runs ({name}) is only known when the command runs.", {
        name: detail,
      });
    case "privilege":
      return t("It asks for administrator rights ({name}).", { name: detail });
    case "env_var":
      return t("It sets {name}, which changes which programs run or what they load.", {
        name: detail,
      });
    case "env_split":
    case "env_chdir":
      return t("It changes how env runs the command, which no rule can check.");
    case "git_config":
    case "git_exec_path":
      return t(
        "It changes git's settings for this command, which can make git run another program.",
      );
    case "patch_paths_unread":
      return t(
        "Sub Rosa could not tell every file this patch writes, and you have not trusted this folder yet.",
      );
    case "folder_linter":
      return t(
        "After this write, the assistant's runtime checks the file with this folder's own {program}, which runs the folder's code. You have not trusted this folder yet.",
        { program: detail },
      );
    case "sed_exec":
      return t("Its sed script can write files or run commands.");
    case "awk_exec":
      return t("Its awk program can write files or run commands.");
    case "sed_script":
      return t("Its sed script does more than replace, print or delete text.");
    case "awk_program":
      return t("Its awk program does more than read and print text.");
    case "sed_in_place_ambiguous":
    case "sed_in_place_apart":
      return t("Its sed -i is read differently by the sed of macOS and the sed of Linux.");
    case "windows_path":
      return t("{path} is written the way Windows names files, which Sub Rosa does not read.", {
        path: detail,
      });
    case "link_created":
      return t(
        "It creates a link to {target}, whose meaning depends on the folder the link sits in.",
        { target: detail },
      );
    case "env_changed":
      return t(
        "The terminal's environment changed {name} since the run began, which can change what commands run.",
        { name: detail },
      );
    case "hard_linked":
      return t("{path} has another name on disk, so writing it writes that file too.", {
        path: detail,
      });
    case "copy_unknown":
      return t("Sub Rosa cannot tell which files this copy replaces in its folder.");
    case "copy_too_large":
      return t("This copy replaces more files than Sub Rosa reads.");
    case "git_location":
      return t(
        "It tells git where its repository is ({option}), and git runs what that repository's settings name.",
        { option: detail },
      );
    case "interpreter_input":
      return t("It runs code it reads from its input, which no rule can check.");
    case "env_unknown":
      return t(
        "Sub Rosa cannot read the terminal's environment, so it cannot tell what commands will run.",
      );
    case "project_hook":
      // The hook's own words (the folder's), inside the app's sentence.
      return detail
        ? t("A hook of this folder asks you to confirm: {reason}", { reason: detail })
        : t("A hook of this folder asks you to confirm this call.");
    case "nothing_judged":
      return t("Sub Rosa found no command it could judge in this request.");
    case "glob_too_many":
      return t("{word} names more files than Sub Rosa reads.", { word: detail });
    case "arithmetic":
    case "subscript":
    case "array":
    case "double_bracket":
      return t(
        "It evaluates arithmetic or an index, which can run a command hidden in a variable.",
      );
    case "expansion_operator":
      return t("It expands {word} with an operator, which Sub Rosa does not read.", {
        word: detail,
      });
    case "declaration":
      return t("It declares a variable with {name}, which no rule can check.", { name: detail });
    case "export":
    case "loop_variable":
      return t("It sets {name}, which changes which programs run or what they load.", {
        name: detail,
      });
    case "unset":
      return t("It removes a variable, which can change what later commands run.");
    case "case":
      return t("It uses case, whose branches Sub Rosa does not read.");
    case "heredoc_expansion":
      return t("Its here-document expands text when the command runs.");
    case "tar_exec":
    case "rsync_exec":
      return t("It lets this program run another one.");
    case "other_shell":
      return t("It runs {shell}, whose commands Sub Rosa does not read.", { shell: detail });
    case "shell_rcfile":
      return t(
        "It starts a shell that first runs {file}, named on the command line. You have not trusted this folder yet.",
        { file: detail },
      );
    case "shell_by_path":
      return t(
        "It starts {shell}, which reads your start-up files without Sub Rosa's guard. You have not trusted this folder yet.",
        { shell: detail },
      );
    case "exec_options":
      return t(
        "It runs a command under another name or with an emptied environment (exec), which Sub Rosa cannot follow. You have not trusted this folder yet.",
      );
    case "option_danger":
      return t("Its option {option} runs another program or writes a file.", { option: detail });
    case "option_unknown":
      return t("Sub Rosa does not know what its option {option} does.", { option: detail });
    case "option_not_in_rule":
      return t("Your rule {rule} does not name its option {option}.", {
        rule: text(reason.rule),
        option: detail,
      });
    case "computed_word":
      return t("{word} is only known when the command runs.", { word: detail });
    case "glob_word":
      return t("{word} names files that are only known when the command runs.", {
        word: detail,
      });
    case "xargs_input":
      return t("It runs a command on whatever xargs reads, which no rule can check.");
    case "computed_variable":
    case "nameref":
      return t("It writes a variable whose name is only known when the command runs.");
    case "variable_callback":
      return t("It runs a command for each line it reads.");
    case "unknown_folder":
      return t("Sub Rosa cannot tell which folder it runs in.");
    case "control_byte":
    case "uncovered_byte":
    case "unparsed_expansion":
    case "ansi_c_escape":
    case "pattern_syntax":
    case "translated_string":
    case "select":
    case "grammar":
    case "unparsed":
      return t("Sub Rosa cannot read this command in full.");
    case "too_long":
    case "too_many":
    case "too_deep":
      return t("This command is too long or too nested for Sub Rosa to read.");
    case "unverified":
      return t("Sub Rosa could not check this request against your rules.");
    default:
      return t("No rule can decide this request.");
  }
}

function headline(card: RuleCard): string {
  const command = text(card.command);
  switch (card.tool) {
    case "terminal":
      return t("The agent asks to run {command}.", { command });
    case "execute_code":
      return t("The agent asks to run this code: {command}", { command });
    case "process":
      return t("The agent asks to type into a running program: {command}", { command });
    case "read_file":
    case "search_files":
      return t("The agent asks to read {path}.", { path: command });
    case "write_file":
    case "patch":
      return t("The agent asks to change {path}.", { path: command });
    default:
      return t("The agent asks to use a tool your rules do not cover.");
  }
}

/** The description to show for a rule approval; null for any other. */
export function ruleApprovalDescription(description: unknown): string | null {
  const card = parseCard(description);
  if (card === null) return null;
  const sentences = [headline(card)];
  // Auto's judge gave this call back to the person (lot C8.1): the reason
  // first, as Rust wrote it, in the person's language.
  const auto = (card.auto ?? {}) as { sentence?: unknown };
  if (text(auto.sentence)) sentences.push(t(text(auto.sentence)));
  const judged = Array.isArray(card.subcommands) ? (card.subcommands as Judged[]) : [];
  for (const sub of judged) {
    const reasons = Array.isArray(sub.reasons) ? (sub.reasons as Reason[]) : [];
    for (const reason of reasons) {
      sentences.push(ruleReasonText(reason, text(sub.text)));
    }
  }
  const strings = (value: unknown) =>
    Array.isArray(value) ? value.filter((file): file is string => typeof file === "string") : [];
  const secrets = [...strings(card.secrets), ...strings(card.possible_secrets)];
  const exposes = secrets.length > 0 || card.secrets_unknown === true;
  if (exposes) {
    const model = (card.model ?? {}) as {
      id?: unknown;
      name?: unknown;
      tee?: unknown;
      attested?: unknown;
    };
    const name = text(model.name) || text(model.id);
    const files =
      secrets.length > 0 ? secrets.slice(0, 3).join(", ") : t("the project's secret files");
    sentences.push(
      model.tee === true && name
        ? model.attested === true
          ? t(
              "If you allow it, the content of {files} goes to {model}, which Carpe Diem lists as running in a TEE with attestation.",
              { files, model: name },
            )
          : t(
              "If you allow it, the content of {files} goes to {model}, which Carpe Diem lists as end-to-end encrypted.",
              { files, model: name },
            )
        : t("If you allow it, the content of {files} goes to the model of this run.", { files }),
    );
  }
  if (exposes && card.kernel === false) {
    sentences.push(
      t(
        "Without the sandbox, Sub Rosa can only tell what a command reads from its words: a program may still reach a secret file it does not name.",
      ),
    );
  }
  if (exposes) {
    sentences.push(
      t("Sub Rosa asks again each time the agent reads a file that may hold secrets."),
    );
    // What the reading leaves unprotected, said where the reading is asked
    // (D8-4): the closed list of default passwords (ADR-0126).
    sentences.push(
      t(
        "A few passwords, such as password, changeme or admin, are not protected here because they appear everywhere: they are default or very common passwords, which an attacker tries first ({link}).",
        { link: DEFAULT_PASSWORDS_ADR },
      ),
    );
    // The cost of an approval, said only where one is possible: a model the
    // catalog lists in a TEE (any other is refused, and never claimed one).
    if ((card.model as { tee?: unknown } | undefined)?.tee === true) {
      sentences.push(
        t(
          "Afterwards, this conversation goes only to a model that runs in a TEE for as long as it holds what it read, even after you forget it in Settings, Privacy. The agent's summaries, compressions and image reading go there too, until you forget it. The model can still send what it reads to the internet from the sandbox.",
        ),
      );
    }
  } else if (card.session === false) {
    sentences.push(
      t("Part of this request is known only when it runs, so this session will ask again."),
    );
  }
  if (typeof card.project_rules === "string") {
    sentences.push(t("This project's own rules file is not read until you trust the project."));
  }
  if (card.untrusted === true) {
    sentences.push(
      t(
        "You have not trusted this folder yet, so its builds, tests and scripts ask before they run.",
      ),
    );
  }
  if (typeof card.project_rules_read === "string") {
    sentences.push(t("You trust this project, so its own rules file counts after yours."));
  }
  if (typeof card.set_aside === "number" && card.set_aside > 0) {
    sentences.push(
      card.set_aside === 1
        ? t("Sub Rosa set aside one of your rules because one of its examples is wrong.")
        : t("Sub Rosa set aside {count} of your rules because their examples are wrong.", {
            count: card.set_aside,
          }),
    );
  }
  return [...new Set(sentences)].join(" ");
}

/** Whether "always" may be offered: for a rule approval, only when every
 * reason it asks is one a rule answers. */
export function ruleApprovalAllowsAlways(description: unknown): boolean {
  const card = parseCard(description);
  return card === null || keepable(card);
}

type Pending = {
  proposals: RuleProposal[];
  sandboxed: boolean;
  keepable: boolean;
  /** Whether "this session" can hold this card's answer. */
  session: boolean;
  /** The card's own identifier, used once to answer "this session". */
  cardId: string;
  /** Whether the card offers to trust the chat's folder. Which folder is
   * the app's own record of the chat's Code mode, never a path in the card
   * (the runtime relays it). */
  offerTrust: boolean;
  /** The check this edit changes, which the person may unlock for the
   * run (lot C8.1); the ticket is the app's own. */
  unlock: { ticket: string; file: string } | null;
};

/** Rule approvals by session and request: what the card proposes, and the
 * person's edits. */
const pending = new Map<string, Pending>();
const edits = new Map<string, string[]>();

function pendingKey(sessionId: string | undefined, requestId: string): string {
  return `${sessionId ?? ""}\u0000${requestId}`;
}

function unlockOf(card: RuleCard): { ticket: string; file: string } | null {
  const unlock = (card.unlock ?? {}) as { ticket?: unknown; file?: unknown };
  const ticket = text(unlock.ticket);
  const file = text(unlock.file);
  return /^[0-9a-f]{32}$/.test(ticket) && file ? { ticket, file } : null;
}

/** The person lifts the lock of a card's check for this run (lot C8.1):
 * the agent's next edits of that file go on without asking, still written
 * by the app. A refusal is thrown, for the window to say. */
export async function unlockCheck(
  sessionId: string | undefined,
  requestId: string,
): Promise<string | null> {
  const asked = pending.get(pendingKey(sessionId, requestId));
  if (!asked?.unlock || !sessionId) return null;
  // Rust holds the ticket to the session and the file the card showed, and
  // names the file it unlocked: that is what the card says afterwards.
  const confirmed = await invoke<string>("code_auto_unlock", {
    ticket: asked.unlock.ticket,
    sessionId,
    file: asked.unlock.file,
  });
  asked.unlock = null;
  return typeof confirmed === "string" ? confirmed : null;
}

/** Notes an approval the runtime asks for, when it is a code rule's. */
export function rememberRuleApproval(
  sessionId: string | undefined,
  requestId: string,
  rule: unknown,
  description: unknown,
): void {
  if (typeof rule !== "string" || !RULE_KEY.test(rule)) return;
  const card = parseCard(description);
  if (card === null) return;
  pending.set(pendingKey(sessionId, requestId), {
    proposals: proposalsOf(card),
    sandboxed: card.sandboxed !== false,
    keepable: keepable(card),
    session: card.session === true,
    cardId: text(card.card_id),
    offerTrust: card.offer_trust === true,
    unlock: unlockOf(card),
  });
  if (pending.size > 256) {
    const first = pending.keys().next().value;
    if (first !== undefined) {
      pending.delete(first);
      edits.delete(first);
    }
  }
}

/** The rule approval behind a card, if it is one. */
export function ruleApprovalFor(
  sessionId: string | undefined,
  requestId: string,
): Pending | undefined {
  return pending.get(pendingKey(sessionId, requestId));
}

/** The person changed the rule a card will keep. */
export function setRuleEdit(
  sessionId: string | undefined,
  requestId: string,
  index: number,
  pattern: string,
): void {
  const key = pendingKey(sessionId, requestId);
  const asked = pending.get(key);
  if (!asked) return;
  const current = edits.get(key) ?? asked.proposals.map((proposal) => proposal.pattern);
  current[index] = pattern;
  edits.set(key, current);
}

/** The rules "always" keeps for a card, as the person left them. */
export function rulesToKeep(sessionId: string | undefined, requestId: string): RuleProposal[] {
  const key = pendingKey(sessionId, requestId);
  const asked = pending.get(key);
  if (!asked) return [];
  const edited = edits.get(key);
  return asked.proposals.map((proposal, index) => ({
    ...proposal,
    pattern: (edited?.[index] ?? proposal.pattern).trim(),
  }));
}

/** What the runtime is told: "always" and "this session" on a rule's card
 * are "once" there, since the app keeps the answer itself. */
export function runtimeChoice(
  sessionId: string | undefined,
  requestId: string,
  choice: string,
): string {
  const asked = pending.get(pendingKey(sessionId, requestId));
  return asked && (choice === "always" || choice === "session") ? "once" : choice;
}

/** The person answered `choice`: an "always" on a rule's card keeps its
 * rules in the person's settings; "this session" keeps them (or the exact
 * request) for the session, in the app. A refusal is thrown, for the
 * window to say. */
export async function keepRuleAnswer(
  sessionId: string | undefined,
  requestId: string,
  choice: string,
): Promise<void> {
  const key = pendingKey(sessionId, requestId);
  const asked = pending.get(key);
  if (!asked) return;
  const rules = rulesToKeep(sessionId, requestId);
  pending.delete(key);
  edits.delete(key);
  if (choice === "session") {
    if (!asked.session || !asked.cardId) return;
    await invoke("code_rules_keep", {
      rules: asked.keepable ? rules : [],
      cardId: asked.cardId,
    });
    return;
  }
  if (choice !== "always" || !asked.keepable) return;
  await invoke("code_rules_keep", { rules });
}

/** The label the runtime gives a rule approval's target. */
export const RULE_APPROVAL_TARGET =
  /^<(terminal|execute_code|process|write_file|patch|read_file|search_files)> \(plugin approval rule\)$/;
