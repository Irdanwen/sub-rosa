/**
 * Committing with the repository's hooks from the terminal (ADR-0126,
 * addendum 2026-11-15, audit of P5, D9): the panel copies the message
 * alone, as plain text, and shows fixed commands, never one built with the
 * message in it. The clipboard is a fake: nothing touches the desktop.
 */

import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { CommitHelp } from "../components/code/git/CommitHelp";

afterEach(cleanup);

const HOSTILE = "fix & calc.exe & rem\n$(rm -rf ~) `id` it's \\' \"quoted\" %PATH%";

function mount(message: string) {
  const copied: string[] = [];
  const view = render(
    <CommitHelp
      message={message}
      clipboard={{
        writeText: async (text) => {
          copied.push(text);
        },
      }}
      onCopied={() => undefined}
      onError={() => undefined}
    />,
  );
  return { copied, view };
}

describe("the commit help of the git panel", () => {
  it("copies exactly the message, nothing around it", async () => {
    const { copied } = mount(HOSTILE);
    await act(async () => {
      fireEvent.click(screen.getByRole("button"));
    });
    expect(copied).toEqual([HOSTILE]);
  });

  it("shows commands that do not depend on the message", () => {
    const first = mount(HOSTILE).view.container.textContent ?? "";
    cleanup();
    const second = mount("Add a flag").view.container.textContent ?? "";
    expect(first).toBe(second);
    expect(first).toContain("git commit -F -");
    expect(first).not.toContain("calc.exe");
    expect(first).not.toContain("Add a flag");
  });
});
