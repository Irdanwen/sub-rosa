// The runtime's plugin asks for a check with a short code and its details;
// the app turns it into a sentence of its catalogs, keeps the person's
// "always" in its own registry, and says honestly what "always" means
// (ADR-0125 addenda). The Python side writes the same prefix
// (`APPROVAL_CODE`).

import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

import plugin from "../../src-tauri/src/hermes/subrosa_code.py?raw";
import {
  approvalAlwaysNote,
  CHECK_APPROVAL_CODE,
  checkApprovalDescription,
  keepCheckAnswer,
  rememberCheckRule,
} from "../lib/code/check-approval";

const RULE = "plugin_rule:subrosa_checks:0123456789abcdef";

describe("a check's approval", () => {
  beforeEach(() => invoke.mockReset());

  it("is written with the prefix the plugin sends", () => {
    expect(plugin).toContain(`APPROVAL_CODE = "${CHECK_APPROVAL_CODE}"`);
  });

  it("reads as a sentence naming the command, the folder and where it comes from", () => {
    const details = {
      kind: "check",
      id: "script:test",
      command: "pnpm run test",
      source: "package.json script `test`: vitest run",
      origin: { code: "package_script", name: "test", detail: "vitest run" },
      folder: "/work/app",
    };
    const text = checkApprovalDescription(CHECK_APPROVAL_CODE + JSON.stringify(details));
    expect(text).toContain("script:test");
    expect(text).toContain("pnpm run test");
    expect(text).toContain("/work/app");
    expect(text).toContain("the package.json script test: vitest run");
    expect(text).not.toContain("package.json script `test`");
    expect(text).not.toContain(CHECK_APPROVAL_CODE.trim());
    const format = checkApprovalDescription(
      CHECK_APPROVAL_CODE + JSON.stringify({ ...details, kind: "format", id: "format:prettier" }),
    );
    expect(format).toContain("formatter");
  });

  it("leaves any other description as the runtime wrote it, and survives a bad one", () => {
    expect(checkApprovalDescription("Delete the build directory")).toBe(
      "Delete the build directory",
    );
    expect(checkApprovalDescription(`${CHECK_APPROVAL_CODE}{not json`)).toBe(
      "The agent asks to run one of this folder's checks.",
    );
  });

  it("keeps an always on a check in the app's registry, and nothing else", async () => {
    rememberCheckRule("ap-1", RULE);
    rememberCheckRule("ap-2", "recursive delete");
    rememberCheckRule("ap-3", RULE);
    await keepCheckAnswer("ap-1", "always");
    await keepCheckAnswer("ap-2", "always");
    await keepCheckAnswer("ap-3", "once");
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("code_trust_confirm", { rule: RULE });
  });

  it("says what always means: for good on a check, until the agent restarts otherwise", () => {
    expect(approvalAlwaysNote("<mcp__subrosa_checks__run_checks> (plugin approval rule)")).toBe(
      "Always keeps this folder's check confirmed for good.",
    );
    expect(approvalAlwaysNote("rm -rf build")).toBe(
      "Always allows matching requests until the agent restarts.",
    );
  });
});
