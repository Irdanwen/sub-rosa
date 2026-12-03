import { renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { relativeTo, treeOf } from "../lib/code/files";
import { nextMode, useRunMode } from "../lib/code/modes";
import {
  actionOf,
  codeCommands,
  codeShortcutMap,
  shortcutMayAct,
  shortcutOf,
  stepBeforeLast,
} from "../lib/code/shortcuts";
import { outputBytes } from "../lib/code/terminal";
import type { TimelineStep } from "../lib/code/timeline";

const key = (init: KeyboardEventInit) => new KeyboardEvent("keydown", init);

describe("the person's terminal (lot C2.4)", () => {
  it("joins a character Rust cut across two chunks", () => {
    const bytes = new TextEncoder().encode("é");
    const first = btoa(String.fromCharCode(bytes[0] ?? 0));
    const second = btoa(String.fromCharCode(bytes[1] ?? 0));
    const joined = new Uint8Array([...outputBytes(first), ...outputBytes(second)]);
    expect(new TextDecoder().decode(joined)).toBe("é");
  });
});

describe("the run's mode (lot C2.5)", () => {
  it("steps between Plan and Build, never into Auto", () => {
    expect(nextMode("plan")).toBe("build");
    expect(nextMode("build")).toBe("plan");
    expect(nextMode("auto")).toBe("plan");
  });

  it("shows Plan until Rust answers, as the service holds a run it does not know", () => {
    const { result } = renderHook(() => useRunMode("never-answered", false));
    expect(result.current.mode.mode).toBe("plan");
  });
});

describe("the folder's tree (lot C2.6)", () => {
  const folder = "/work/p";
  const entries = [
    { name: "b.ts", path: "/work/p/b.ts", kind: "file" },
    { name: ".git", path: "/work/p/.git", kind: "directory", children: [] },
    {
      name: "src",
      path: "/work/p/src",
      kind: "directory",
      children: [{ name: "a.rs", path: "/work/p/src/a.rs", kind: "file" }],
    },
    { name: "x", path: "/elsewhere/x", kind: "file" },
  ];

  it("lists folders first, relative paths, and never .git or what is outside", () => {
    const tree = treeOf(folder, entries);
    expect(tree.map((node) => node.path)).toEqual(["src", "b.ts"]);
    expect(tree[0]?.children[0]).toMatchObject({ path: "src/a.rs", kind: "file" });
  });

  it("names a path inside the folder only", () => {
    expect(relativeTo("/work/p/", "/work/p/src/a.rs")).toBe("src/a.rs");
    expect(relativeTo("/work/p", "/work/p2/a")).toBeNull();
  });
});

describe("the keyboard map (lot C2.7)", () => {
  it("has a shortcut for each line of section 6, each with a palette command", () => {
    const shortcuts = codeShortcutMap().map((item) => item.shortcut);
    for (const shortcut of ["J K · A R · C", "⇧Tab · ⌥⇧P", "⌘↵", "Esc", "⌃`", "⌘Z", "⌘O"]) {
      expect(shortcuts).toContain(shortcut);
    }
    const ran: string[] = [];
    const commands = codeCommands({ mode: () => ran.push("mode"), files: () => ran.push("files") });
    expect(commands.map((command) => command.id)).toEqual(["code:mode", "code:files"]);
    commands[0]?.run();
    expect(ran).toEqual(["mode"]);
  });

  it("reads each shortcut from its keys", () => {
    expect(shortcutOf(key({ key: "`", ctrlKey: true }))).toBe("terminal");
    expect(shortcutOf(key({ key: "Tab", shiftKey: true }))).toBe("mode");
    expect(shortcutOf(key({ key: "Enter", metaKey: true }))).toBe("approve");
    expect(shortcutOf(key({ key: "z", metaKey: true }))).toBe("rewind");
    expect(shortcutOf(key({ key: "z", metaKey: true, shiftKey: true }))).toBeNull();
    expect(shortcutOf(key({ key: "o", ctrlKey: true }))).toBe("editor");
    expect(shortcutOf(key({ key: "Tab" }))).toBeNull();
  });

  it("switches the mode from anywhere with an alternative that takes no Tab (L21)", () => {
    // ⌥⇧P, read by its physical key (Option changes the character).
    const chord = key({ key: "∏", code: "KeyP", altKey: true, shiftKey: true });
    expect(shortcutOf(chord)).toBe("mode-anywhere");
    expect(shortcutOf(key({ key: "P", code: "KeyP", altKey: true, shiftKey: true }))).toBe(
      "mode-anywhere",
    );
    // Without Option, without Shift, or with a command key, it is not.
    expect(shortcutOf(key({ key: "P", code: "KeyP", shiftKey: true }))).toBeNull();
    expect(shortcutOf(key({ key: "p", code: "KeyP", altKey: true }))).toBeNull();
    expect(
      shortcutOf(key({ key: "P", code: "KeyP", altKey: true, shiftKey: true, metaKey: true })),
    ).toBeNull();
    expect(
      shortcutOf(key({ key: "P", code: "KeyP", altKey: true, shiftKey: true, ctrlKey: true })),
    ).toBeNull();
    // It acts in the composer, on a button and on the page, while ⇧Tab
    // still leaves the focus's way back alone.
    const field = document.createElement("textarea");
    const button = document.createElement("button");
    expect(shortcutMayAct("mode-anywhere", field)).toBe(true);
    expect(shortcutMayAct("mode-anywhere", button)).toBe(true);
    expect(shortcutMayAct("mode-anywhere", document.body)).toBe(true);
    expect(shortcutMayAct("mode", field)).toBe(false);
    expect(actionOf("mode-anywhere")).toBe("mode");
    expect(actionOf("mode")).toBe("mode");
    expect(actionOf("approve")).toBe("approve");
    // The map names it beside ⇧Tab, for the palette.
    expect(codeShortcutMap().find((item) => item.id === "mode")?.shortcut).toBe("⇧Tab · ⌥⇧P");
  });

  it("leaves a field its own keys, and ⇧Tab to the focus", () => {
    const field = document.createElement("textarea");
    const button = document.createElement("button");
    expect(shortcutMayAct("rewind", field)).toBe(false);
    expect(shortcutMayAct("rewind", document.body)).toBe(true);
    expect(shortcutMayAct("approve", field)).toBe(false);
    expect(shortcutMayAct("mode", button)).toBe(false);
    expect(shortcutMayAct("mode", document.body)).toBe(true);
    expect(shortcutMayAct("terminal", field)).toBe(true);
  });

  it("goes back to the step before the last that stands", () => {
    const step = (n: number, fields: Partial<TimelineStep> = {}): TimelineStep => ({
      n,
      attribution: "tool",
      tree: "t",
      files: ["f"],
      at: "",
      ...fields,
    });
    expect(stepBeforeLast([step(0, { attribution: "start" }), step(1), step(2)])).toBe(1);
    expect(stepBeforeLast([step(0, { attribution: "start" }), step(1)])).toBe(0);
    expect(
      stepBeforeLast([
        step(0, { attribution: "start" }),
        step(1),
        step(2),
        step(3, { attribution: "rewind", rewoundTo: 1 }),
        step(4),
      ]),
    ).toBe(1);
    expect(stepBeforeLast([step(0, { attribution: "start" })])).toBeNull();
  });
});
