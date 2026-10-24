// The runtime's plugin asks for a check with a short code and its details;
// the app turns it into a sentence of its catalogs (ADR-0125 addendum). The
// Python side writes the same prefix (`APPROVAL_CODE`).

import { describe, expect, it } from "vitest";
import plugin from "../../src-tauri/src/hermes/subrosa_code.py?raw";
import { CHECK_APPROVAL_CODE, checkApprovalDescription } from "../lib/code/check-approval";

describe("a check's approval", () => {
  it("is written with the prefix the plugin sends", () => {
    expect(plugin).toContain(`APPROVAL_CODE = "${CHECK_APPROVAL_CODE}"`);
  });

  it("reads as a sentence naming the command and the folder", () => {
    const details = {
      kind: "check",
      id: "script:test",
      command: "pnpm run test",
      source: "package.json script `test`: vitest run",
      folder: "/work/app",
    };
    const text = checkApprovalDescription(CHECK_APPROVAL_CODE + JSON.stringify(details));
    expect(text).toContain("script:test");
    expect(text).toContain("pnpm run test");
    expect(text).toContain("/work/app");
    expect(text).not.toContain(CHECK_APPROVAL_CODE.trim());
    expect(text).not.toContain("restarts");
    const format = checkApprovalDescription(
      CHECK_APPROVAL_CODE + JSON.stringify({ ...details, kind: "format", id: "format:prettier" }),
    );
    expect(format).toContain("formatter");
    expect(format).toContain("pnpm run test");
  });

  it("leaves any other description as the runtime wrote it, and survives a bad one", () => {
    expect(checkApprovalDescription("Delete the build directory")).toBe(
      "Delete the build directory",
    );
    expect(checkApprovalDescription(`${CHECK_APPROVAL_CODE}{not json`)).toBe(
      "The agent asks to run one of this folder's checks.",
    );
  });
});
