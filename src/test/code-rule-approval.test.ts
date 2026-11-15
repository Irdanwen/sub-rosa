// A code rule asks before a call with a short code and its card (lot C3.1,
// ADR-0126); the app turns it into sentences of its catalogs, offers
// "always" only when a rule can answer every reason, and keeps the rules the
// card shows, as the person left them. The Python side writes the same
// prefix (`RULE_APPROVAL_CODE`).

import { render, screen, fireEvent } from "@testing-library/react";
import { createElement } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

import plugin from "../../src-tauri/src/hermes/subrosa_code.py?raw";
import { ApprovalDescription } from "../components/code/RuleApproval";
import type { AgentChatApprovalPart } from "../lib/agent-chat-runtime";
import { approvalAlwaysNote } from "../lib/code/check-approval";
import {
  keepRuleAnswer,
  RULE_APPROVAL_CODE,
  rememberRuleApproval,
  ruleApprovalFor,
  ruleApprovalAllowsAlways,
  ruleApprovalDescription,
  runtimeChoice,
} from "../lib/code/rule-approval";

const KEY = "plugin_rule:subrosa_rule:0123456789abcdef";

const asked = {
  tool: "terminal",
  command: "ls; git checkout -b x; rm -rf ~",
  subcommands: [
    { text: "git checkout -b x", action: "ask", reasons: [{ code: "no_rule" }] },
    {
      text: "rm -rf ~",
      action: "ask",
      reasons: [
        { code: "rule", rule: 'ask terminal "rm -*r*"', source: "default" },
        { code: "external_directory", detail: "~" },
      ],
    },
  ],
  proposals: [
    { tool: "terminal", pattern: "git checkout *", subject: "git checkout -b x" },
    { tool: "external_directory", pattern: "~/*", subject: "~" },
  ],
  keepable: true,
  session: true,
  card_id: "c0ffee",
  sandboxed: false,
  project_rules: ".subrosa/rules.json",
};

describe("a code rule's approval", () => {
  beforeEach(() => invoke.mockReset());

  it("is written with the prefix and the key the plugin sends", () => {
    expect(plugin).toContain(`RULE_APPROVAL_CODE = "${RULE_APPROVAL_CODE}"`);
    expect(plugin).toContain('RULE_PREFIX = "subrosa_rule:"');
  });

  it("names the command, each reason and the paths out of the project", () => {
    const text = ruleApprovalDescription(RULE_APPROVAL_CODE + JSON.stringify(asked)) ?? "";
    expect(text).toContain("The agent asks to run ls; git checkout -b x; rm -rf ~.");
    expect(text).toContain("No rule covers git checkout -b x yet.");
    expect(text).toContain("Sub Rosa asks first for rm -rf ~.");
    expect(text).toContain("~ is outside this project.");
    expect(text).toContain("not read until you trust the project");
    expect(text).not.toContain(RULE_APPROVAL_CODE.trim());
    expect(ruleApprovalDescription("Delete the build directory")).toBeNull();
    // A card that cannot be read still says what it is.
    expect(ruleApprovalDescription(`${RULE_APPROVAL_CODE}{oops`)).toContain("tool your rules");
  });

  it("offers always only when every reason is one a rule answers", () => {
    expect(ruleApprovalAllowsAlways(RULE_APPROVAL_CODE + JSON.stringify(asked))).toBe(true);
    const floor = {
      ...asked,
      subcommands: [{ text: "eval x", action: "ask", reasons: [{ code: "eval" }] }],
      proposals: [],
      keepable: false,
    };
    expect(ruleApprovalAllowsAlways(RULE_APPROVAL_CODE + JSON.stringify(floor))).toBe(false);
    expect(ruleApprovalDescription(RULE_APPROVAL_CODE + JSON.stringify(floor))).toContain("eval");
    expect(ruleApprovalAllowsAlways("Delete the build directory")).toBe(true);
  });

  it("reads only whether the card offers to trust the folder, never a path in it", () => {
    rememberRuleApproval("rt", "req-t1", KEY, RULE_APPROVAL_CODE + JSON.stringify(asked));
    expect(ruleApprovalFor("rt", "req-t1")?.offerTrust).toBe(false);
    const forged = { ...asked, offer_trust: true, trust_folder: "/Users/me" };
    rememberRuleApproval("rt", "req-t2", KEY, RULE_APPROVAL_CODE + JSON.stringify(forged));
    const pending = ruleApprovalFor("rt", "req-t2");
    expect(pending?.offerTrust).toBe(true);
    expect(JSON.stringify(pending)).not.toContain("/Users/me");
  });

  it("shows the rules always keeps, editable, and the run without a sandbox", async () => {
    rememberRuleApproval("rt", "req-1", KEY, RULE_APPROVAL_CODE + JSON.stringify(asked));
    const part: AgentChatApprovalPart = {
      type: "approval",
      id: "req-1",
      sessionId: "rt",
      command: "<terminal> (plugin approval rule)",
      description: "described",
      allowPermanent: true,
      status: "pending",
    };
    render(createElement(ApprovalDescription, { part }));
    expect(screen.getByText(/Without sandbox/)).toBeTruthy();
    const input = screen.getByLabelText("Rule for git checkout -b x") as HTMLInputElement;
    expect(input.value).toBe("git checkout *");
    fireEvent.change(input, { target: { value: "git checkout -b *" } });
    expect(runtimeChoice("rt", "req-1", "always")).toBe("once");
    // "This session" is kept by the app too: the runtime never remembers a
    // rule's answer by its text.
    expect(runtimeChoice("rt", "req-1", "session")).toBe("once");
    expect(runtimeChoice("rt", "req-1", "deny")).toBe("deny");
    await keepRuleAnswer("rt", "req-1", "always");
    expect(invoke).toHaveBeenCalledWith("code_rules_keep", {
      rules: [
        { tool: "terminal", pattern: "git checkout -b *", subject: "git checkout -b x" },
        { tool: "external_directory", pattern: "~/*", subject: "~" },
      ],
    });
    // "This session" keeps the rules as edited, for the session the card's
    // key names.
    rememberRuleApproval("rt", "req-2", KEY, RULE_APPROVAL_CODE + JSON.stringify(asked));
    invoke.mockReset();
    await keepRuleAnswer("rt", "req-2", "session");
    expect(invoke).toHaveBeenCalledWith("code_rules_keep", {
      rules: [
        { tool: "terminal", pattern: "git checkout *", subject: "git checkout -b x" },
        { tool: "external_directory", pattern: "~/*", subject: "~" },
      ],
      cardId: "c0ffee",
    });
    // A card whose request has a computed word holds nothing for the
    // session, and says so.
    const computed = { ...asked, proposals: [], keepable: false, session: false };
    expect(ruleApprovalDescription(RULE_APPROVAL_CODE + JSON.stringify(computed))).toContain(
      "this session will ask again",
    );
    rememberRuleApproval("rt", "req-3", KEY, RULE_APPROVAL_CODE + JSON.stringify(computed));
    invoke.mockReset();
    await keepRuleAnswer("rt", "req-3", "session");
    expect(invoke).not.toHaveBeenCalled();
    // Once answered, nothing more is kept.
    await keepRuleAnswer("rt", "req-2", "once");
    expect(invoke).not.toHaveBeenCalled();
  });

  it("names the option or the word an allow could not vouch for", () => {
    const card = {
      tool: "terminal",
      command: "rg --pre sh foo; ls *",
      subcommands: [
        {
          text: "rg --pre sh foo",
          action: "ask",
          reasons: [{ code: "option_danger", detail: "--pre" }],
        },
        { text: "ls *", action: "ask", reasons: [{ code: "glob_word", detail: "*" }] },
      ],
      proposals: [],
      keepable: false,
    };
    const text = ruleApprovalDescription(RULE_APPROVAL_CODE + JSON.stringify(card)) ?? "";
    expect(text).toContain("Its option --pre runs another program or writes a file.");
    expect(text).toContain("* names files that are only known when the command runs.");
  });

  it("names a secret file, the model it would go to, and asks again each time", () => {
    const card = {
      tool: "terminal",
      command: "cat .env",
      subcommands: [
        { text: "cat .env", action: "ask", reasons: [{ code: "secret_read", detail: ".env" }] },
      ],
      proposals: [],
      keepable: false,
      session: false,
      secrets: [".env"],
      model: { id: "e2ee-glm-5-2-p", name: "GLM 5.2", tee: true, attested: true },
    };
    const text = ruleApprovalDescription(RULE_APPROVAL_CODE + JSON.stringify(card)) ?? "";
    expect(text).toContain(".env may hold secrets, such as passwords, keys or tokens.");
    expect(text).toContain(
      "If you allow it, the content of .env goes to GLM 5.2, which Carpe Diem lists as running in a TEE with attestation.",
    );
    expect(text).toContain(
      "Sub Rosa asks again each time the agent reads a file that may hold secrets.",
    );
    expect(text).not.toContain("known only when it runs");
    expect(ruleApprovalAllowsAlways(RULE_APPROVAL_CODE + JSON.stringify(card))).toBe(false);
    // A read it cannot resolve names the secret files it may reach.
    const possible = {
      ...card,
      subcommands: [
        {
          text: "cat $(echo x)",
          action: "ask",
          reasons: [{ code: "secret_possible", detail: ".env, config/.env.local" }],
        },
      ],
      secrets: [],
      possible_secrets: [".env", "config/.env.local"],
    };
    const maybe = ruleApprovalDescription(RULE_APPROVAL_CODE + JSON.stringify(possible)) ?? "";
    expect(maybe).toContain(
      "It may read files Sub Rosa cannot name, and this project holds files that may hold secrets: .env, config/.env.local.",
    );
    expect(maybe).toContain("the content of .env, config/.env.local goes to GLM 5.2");
    // What allowing it costs afterwards: forgetting does not reopen the
    // conversation that read (ADR-0126 addendum of 2026-11-11, D6-2).
    expect(maybe).toContain(
      "for as long as it holds what it read, even after you forget it in Settings, Privacy",
    );
    expect(maybe).toContain("image reading go there too, until you forget it");
    // What the reading leaves unprotected (D8-4).
    // Said exactly (D9-5): never "they protect nothing".
    expect(maybe).toContain(
      "are not protected here because they appear everywhere: they are default or very common passwords, which an attacker tries first",
    );
    expect(maybe).not.toContain("protect nothing");
    expect(maybe).toContain("docs/adr/0126-");
    // End-to-end encrypted, without the attestation: never said attested.
    const e2ee = { ...card, model: { id: "x", name: "X", tee: true, attested: false } };
    const said = ruleApprovalDescription(RULE_APPROVAL_CODE + JSON.stringify(e2ee)) ?? "";
    expect(said).toContain("which Carpe Diem lists as end-to-end encrypted.");
    expect(said).not.toContain("attestation");
    // Without the sandbox, the card says the guarantee is weaker.
    const open = { ...card, kernel: false };
    expect(ruleApprovalDescription(RULE_APPROVAL_CODE + JSON.stringify(open)) ?? "").toContain(
      "Without the sandbox, Sub Rosa can only tell what a command reads from its words",
    );
    const held = { ...card, kernel: true };
    expect(ruleApprovalDescription(RULE_APPROVAL_CODE + JSON.stringify(held)) ?? "").not.toContain(
      "Without the sandbox",
    );
    // Never a TEE claim the card does not carry.
    const unknown = {
      ...card,
      model: { id: "claude-opus-5-5", name: "Claude Opus 5.5", tee: false },
    };
    const plain = ruleApprovalDescription(RULE_APPROVAL_CODE + JSON.stringify(unknown)) ?? "";
    expect(plain).toContain("goes to the model of this run.");
    expect(plain).not.toContain("TEE");
  });

  it("asks the rules with the model of the session's last completion", () => {
    expect(plugin).toContain('register_hook("post_api_request", _note_model)');
    expect(plugin).toContain('body["model"] = model');
    expect(plugin).toContain('register_middleware("llm_request", _secret_header)');
  });

  it("says what always means on a rule's card", () => {
    expect(approvalAlwaysNote("<terminal> (plugin approval rule)")).toContain(
      "rules shown above in your settings",
    );
  });
});
