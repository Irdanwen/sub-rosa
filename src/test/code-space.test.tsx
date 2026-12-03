/**
 * The Chat | Code spaces of the sidebar (lot X2). They mount the real
 * sidebar over the real tauri bindings, with a fake bridge that records what
 * the window asks of Rust: a space is a view, so no command that writes may
 * leave when it changes.
 */
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const bridge = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: unknown }[],
  codeSessions: {} as Record<string, string>,
}));

vi.mock("@tauri-apps/api/core", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@tauri-apps/api/core")>();
  return {
    ...actual,
    invoke: vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
      bridge.calls.push({ cmd, args });
      if (cmd === "hermes_bridge_sessions") {
        const now = Date.now() / 1000;
        return {
          sessions: [
            { id: "s-chat", title: "Launch ideas", started_at: now - 100, last_active: now - 50 },
            {
              id: "s-code",
              title: "Fix the timeline test",
              started_at: now - 90,
              last_active: now,
            },
          ],
        };
      }
      if (cmd === "code_review_status") {
        const id = (args as { request: { sessionId: string } }).request.sessionId;
        const folder = bridge.codeSessions[id];
        return folder ? { active: true, folder, base: "git" } : { active: false };
      }
      return null;
    }),
  };
});

import { ShortcutsSheetHost } from "../components/shortcuts/ShortcutsSheet";
import codeSpaceCss from "../styles/code-space.css?raw";
import { SpaceSwitch, useSpaceShortcut } from "../components/sidebar/SpaceSwitch";
import { Sidebar } from "../components/sidebar/Sidebar";
import { openModalCount, useModalFocus } from "../lib/modal-focus";
import {
  currentSpace,
  resetSpaceForTests,
  SPACE_STORAGE_KEY,
  setSpace,
  spaceOfKey,
  spaceShortcutKeys,
  spaceShortcutLabel,
} from "../lib/code/space";

/**
 * What the sidebar may ask of Rust while a space is chosen: reads, and only
 * reads. An allowlist, not a list of what is forbidden: a command nobody
 * thought of (a preference saved, a run touched) fails this test by being new.
 */
const READING = new Set([
  "hermes_bridge_sessions",
  "code_review_status",
  "carpe_diem_get_credits",
  "account_status",
]);

function sidebar() {
  return render(
    <>
      <textarea aria-label="Message" />
      <Sidebar
        notes={[]}
        activeView="agent"
        onChangeView={vi.fn()}
        onSelectNote={vi.fn()}
        onDeleteNote={vi.fn()}
        onOpenMoveDialog={vi.fn()}
        onRemoveNoteFromFolder={vi.fn()}
        onNewAgentSession={vi.fn()}
        onSelectAgentSession={vi.fn()}
      />
    </>,
  );
}

function reduce(matches: boolean) {
  window.matchMedia = ((query: string) => ({
    matches: matches && query.includes("prefers-reduced-motion"),
    media: query,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
    addListener: () => undefined,
    removeListener: () => undefined,
    dispatchEvent: () => false,
    onchange: null,
  })) as typeof window.matchMedia;
}

beforeEach(() => {
  localStorage.clear();
  resetSpaceForTests();
  bridge.calls.length = 0;
  bridge.codeSessions = { "s-code": "/work/sub-rosa" };
  reduce(true);
  // The folder a chat works in is the window's own record.
  localStorage.setItem("june.agent.sessionWorkingDirs", JSON.stringify(bridge.codeSessions));
});

afterEach(() => {
  vi.useRealTimers();
});

describe("the switch", () => {
  it("is a group of two pressed-state buttons, Chat first", () => {
    render(<SpaceSwitch />);
    const group = screen.getByRole("group", { name: "Space" });
    const [chat, code] = within(group).getAllByRole("button");
    expect(chat).toHaveTextContent("Chat");
    expect(code).toHaveTextContent("Code");
    expect(chat).toHaveAttribute("aria-pressed", "true");
    expect(code).toHaveAttribute("aria-pressed", "false");
  });

  it("announces its shortcut in each tooltip", () => {
    render(<SpaceSwitch />);
    expect(screen.getByRole("button", { name: /Code/ }).title).toMatch(/Code space, .*→/);
    expect(screen.getByRole("button", { name: /Chat/ }).title).toMatch(/Chat space, .*←/);
  });

  it("keeps the choice on the device and marks the document", async () => {
    render(<SpaceSwitch />);
    await userEvent.click(screen.getByRole("button", { name: /Code/ }));
    expect(localStorage.getItem(SPACE_STORAGE_KEY)).toBe("code");
    expect(document.documentElement.dataset.space).toBe("code");
    expect(screen.getByRole("button", { name: /Code/ })).toHaveAttribute("aria-pressed", "true");
  });

  it("says the space aloud, politely, on a pointer change and on a key", async () => {
    render(<SpaceSwitch />);
    const status = screen.getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    // Nothing is said at mount: the person changed nothing.
    expect(status).toHaveTextContent("");
    await userEvent.click(screen.getByRole("button", { name: /Code/ }));
    expect(status).toHaveTextContent("Code space");
    act(() => setSpace("chat", "keyboard"));
    expect(status).toHaveTextContent("Chat space");
    act(() => setSpace("code", "keyboard"));
    expect(status).toHaveTextContent("Code space");
  });

  it("says nothing at mount in a development build either, where effects run twice", () => {
    render(
      <StrictMode>
        <SpaceSwitch />
      </StrictMode>,
    );
    expect(screen.getByRole("status")).toHaveTextContent("");
    act(() => setSpace("code", "pointer"));
    expect(screen.getByRole("status")).toHaveTextContent("Code space");
  });

  it("is not drawn: the announcement is for a screen reader only", () => {
    render(<SpaceSwitch />);
    const status = screen.getByRole("status");
    expect(status.className).toBe("space-switch-announcement");
    expect(codeSpaceCss).toMatch(/\.space-switch-announcement\s*{[^}]*clip-path: inset\(50%\)/);
  });

  it("marks a change by key, so the indicator does not slide", () => {
    render(<SpaceSwitch />);
    const group = screen.getByRole("group", { name: "Space" });
    act(() => setSpace("code", "keyboard"));
    expect(group).toHaveAttribute("data-via", "keyboard");
    act(() => setSpace("chat", "pointer"));
    expect(group).toHaveAttribute("data-via", "pointer");
    expect(codeSpaceCss).toMatch(
      /\.space-switch\[data-via="keyboard"\] \.space-switch-indicator\s*{[^}]*transition: none/,
    );
  });

  it("says the hovered, unchosen option can be chosen (a pointer that hovers)", () => {
    expect(codeSpaceCss).toMatch(
      /@media \(hover: hover\) and \(pointer: fine\)\s*{\s*\.space-switch-option\[aria-pressed="false"\]:hover/,
    );
  });

  it("restores the space at the next start", () => {
    localStorage.setItem(SPACE_STORAGE_KEY, "code");
    resetSpaceForTests();
    expect(currentSpace()).toBe("code");
    expect(document.documentElement.dataset.space).toBe("code");
  });
});

describe("the sidebar's two spaces", () => {
  it("lists the Code chats under their folder, and only there", async () => {
    sidebar();
    expect(await screen.findByText("Launch ideas")).toBeInTheDocument();
    expect(screen.queryByText("Fix the timeline test")).toBeNull();
    await userEvent.click(screen.getByTitle(/^Code space/));
    expect(await screen.findByText("Fix the timeline test")).toBeInTheDocument();
    expect(screen.getByText("sub-rosa")).toBeInTheDocument();
    expect(screen.queryByText("Launch ideas")).toBeNull();
  });

  it("moves no data and sends nothing that writes when the space changes", async () => {
    sidebar();
    await screen.findByText("Launch ideas");
    await userEvent.click(screen.getByTitle(/^Code space/));
    await screen.findByText("Fix the timeline test");
    await userEvent.click(screen.getByTitle(/^Chat space/));
    await screen.findByText("Launch ideas");
    const unknown = [...new Set(bridge.calls.map((call) => call.cmd))].filter(
      (cmd) => !READING.has(cmd),
    );
    expect(unknown).toEqual([]);
    expect(localStorage.getItem("june.agent.sessionWorkingDirs")).toBe(
      JSON.stringify(bridge.codeSessions),
    );
  });

  it("shows a first-run guide when no chat is in Code mode", async () => {
    bridge.codeSessions = {};
    localStorage.setItem("june.agent.sessionWorkingDirs", "{}");
    setSpace("code", "restore");
    sidebar();
    expect(await screen.findByText("Work on code, one folder at a time")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Start a chat" })).toBeInTheDocument();
  });

  it("first launch: the guide's button asks the composer's own folder picker, a second one is never made", async () => {
    bridge.codeSessions = {};
    localStorage.setItem("june.agent.sessionWorkingDirs", "{}");
    setSpace("code", "restore");
    sidebar();
    const heard: Array<{ pickFolder?: boolean } | null> = [];
    const listen = (event: Event) => heard.push((event as CustomEvent).detail ?? null);
    window.addEventListener("june:agent:new-session", listen);
    try {
      await userEvent.click(await screen.findByRole("button", { name: "Choose a folder" }));
      await waitFor(() => expect(heard).toEqual([{ pickFolder: true }]));
      await userEvent.click(screen.getByRole("button", { name: "Start a chat" }));
      await waitFor(() => expect(heard).toHaveLength(2));
      expect(heard[1]?.pickFolder).toBeUndefined();
    } finally {
      window.removeEventListener("june:agent:new-session", listen);
    }
  });

  it("names the space with the icon and the title the phone shows too", async () => {
    setSpace("code", "restore");
    sidebar();
    await screen.findByText("Fix the timeline test");
    const mark = document.querySelector(".code-space-title .code-space-mark");
    expect(mark?.textContent).toBe("Code");
    expect(mark?.querySelector("svg")).not.toBeNull();
  });

  it("draws no team where there is none", async () => {
    setSpace("code", "restore");
    sidebar();
    await screen.findByText("Fix the timeline test");
    expect(screen.queryByText(/team/i)).toBeNull();
  });
});

describe("the keyboard", () => {
  it("reads the chord as a space, and nothing else", () => {
    const base = { key: "", metaKey: false, ctrlKey: false, altKey: false, shiftKey: false };
    expect(spaceOfKey({ ...base, key: "ArrowRight", metaKey: true, altKey: true }, true)).toBe(
      "code",
    );
    expect(spaceOfKey({ ...base, key: "ArrowLeft", metaKey: true, altKey: true }, true)).toBe(
      "chat",
    );
    expect(spaceOfKey({ ...base, key: "ArrowRight", shiftKey: true, altKey: true }, false)).toBe(
      "code",
    );
    expect(spaceOfKey({ ...base, key: "ArrowLeft", shiftKey: true, altKey: true }, false)).toBe(
      "chat",
    );
    // Not the chords that other things own off the Mac: Ctrl Alt turns the
    // screen under Intel's drivers, Ctrl Shift selects by word in a field.
    for (const taken of [
      { ctrlKey: true, altKey: true },
      { ctrlKey: true, shiftKey: true },
      { ctrlKey: true, altKey: true, shiftKey: true },
      { altKey: true },
      { shiftKey: true },
    ]) {
      expect(spaceOfKey({ ...base, key: "ArrowRight", ...taken }, false)).toBeNull();
    }
    expect(spaceOfKey({ ...base, key: "ArrowRight", metaKey: true }, true)).toBeNull();
    expect(
      spaceOfKey({ ...base, key: "ArrowRight", metaKey: true, altKey: true, shiftKey: true }, true),
    ).toBeNull();
    expect(
      spaceOfKey({ ...base, key: "ArrowRight", shiftKey: true, altKey: true }, true),
    ).toBeNull();
  });

  it("never takes Ctrl for Cmd: both held is not the chord, on either platform", () => {
    const base = { key: "ArrowRight", metaKey: true, ctrlKey: true, altKey: true, shiftKey: false };
    expect(spaceOfKey(base, true)).toBeNull();
    expect(spaceOfKey(base, false)).toBeNull();
    expect(spaceOfKey({ ...base, ctrlKey: false }, false)).toBeNull();
    expect(spaceOfKey({ ...base, metaKey: false }, true)).toBeNull();
  });

  it("reads the two arrows only, never a neighbouring key", () => {
    const chord = { metaKey: true, ctrlKey: false, altKey: true, shiftKey: false };
    for (const key of ["ArrowUp", "ArrowDown", "Enter", "Tab", " ", "a", "Home", "End"]) {
      expect(spaceOfKey({ ...chord, key }, true)).toBeNull();
    }
  });

  it("names the chord as it is read, on each platform, in the label and in the sheet", () => {
    expect(spaceShortcutLabel("chat", true)).toBe("⌥⌘←");
    expect(spaceShortcutLabel("code", true)).toBe("⌥⌘→");
    expect(spaceShortcutLabel("chat", false)).toBe("Alt Shift ←");
    expect(spaceShortcutLabel("code", false)).toBe("Alt Shift →");
    expect(spaceShortcutKeys("code", true)).toEqual(["alt", "mod", "→"]);
    expect(spaceShortcutKeys("chat", false)).toEqual(["alt", "shift", "←"]);
  });

  it("takes the chord away from the page: the default is prevented", async () => {
    sidebar();
    await screen.findByText("Launch ideas");
    const kept = fireEvent.keyDown(window, { key: "ArrowRight", metaKey: true, altKey: true });
    expect(kept).toBe(false);
    // And a key that is not the chord is left alone.
    expect(fireEvent.keyDown(window, { key: "ArrowRight", metaKey: true })).toBe(true);
  });

  it("is off in Settings, where the switch is not on screen", async () => {
    render(
      <Sidebar
        notes={[]}
        activeView="settings"
        onChangeView={vi.fn()}
        onSelectNote={vi.fn()}
        onDeleteNote={vi.fn()}
        onOpenMoveDialog={vi.fn()}
        onRemoveNoteFromFolder={vi.fn()}
        onNewAgentSession={vi.fn()}
        onSelectAgentSession={vi.fn()}
      />,
    );
    const kept = fireEvent.keyDown(window, { key: "ArrowRight", metaKey: true, altKey: true });
    expect(kept).toBe(true);
    expect(currentSpace()).toBe("chat");
  });

  it("is off under a modal surface", () => {
    function Shortcut() {
      useSpaceShortcut();
      return null;
    }
    function Modal() {
      const ref = { current: null as HTMLDivElement | null };
      useModalFocus(ref);
      return (
        <div
          ref={(node) => {
            ref.current = node;
          }}
          tabIndex={-1}
        >
          A dialog
        </div>
      );
    }
    const { rerender } = render(<Shortcut />);
    rerender(
      <>
        <Shortcut />
        <Modal />
      </>,
    );
    expect(openModalCount()).toBe(1);
    expect(fireEvent.keyDown(window, { key: "ArrowRight", metaKey: true, altKey: true })).toBe(
      true,
    );
    expect(currentSpace()).toBe("chat");
    rerender(<Shortcut />);
    expect(openModalCount()).toBe(0);
    fireEvent.keyDown(window, { key: "ArrowRight", metaKey: true, altKey: true });
    expect(currentSpace()).toBe("code");
  });

  it("leaves the arrows to an input method that is composing", async () => {
    sidebar();
    await screen.findByText("Launch ideas");
    const kept = fireEvent.keyDown(window, {
      key: "ArrowRight",
      metaKey: true,
      altKey: true,
      isComposing: true,
    });
    expect(kept).toBe(true);
    expect(currentSpace()).toBe("chat");
  });

  it("works with the focus in the message box", async () => {
    sidebar();
    await screen.findByText("Launch ideas");
    const field = screen.getByRole("textbox", { name: "Message" });
    field.focus();
    fireEvent.keyDown(field, { key: "ArrowRight", metaKey: true, altKey: true });
    expect(currentSpace()).toBe("code");
    fireEvent.keyDown(field, { key: "ArrowLeft", metaKey: true, altKey: true });
    expect(currentSpace()).toBe("chat");
  });
});

/**
 * The keyboard off the Mac, end to end (X2, final, B-h). jsdom is taken for a
 * Mac, so every test above reads the chord on the Mac; here the window says
 * it is Windows or Linux and the REAL sidebar and sheet read their own
 * platform, with no `mac` argument given by hand: the chord is Alt Shift with
 * an arrow, and Super in the chord, the Mac's own chord, a Ctrl held (AltGr
 * is Ctrl Alt) and a lone Alt or Shift are not it.
 */
describe.each([
  ["Windows", "Win32", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36"],
  ["Linux", "Linux x86_64", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36"],
])("the keyboard on %s", (_name, platform, agent) => {
  let spies: { mockRestore: () => void }[] = [];
  beforeEach(() => {
    spies = [
      vi.spyOn(navigator, "platform", "get").mockReturnValue(platform),
      vi.spyOn(navigator, "userAgent", "get").mockReturnValue(agent),
    ];
  });
  afterEach(() => {
    for (const spy of spies) spy.mockRestore();
  });

  it("goes to a space on Alt Shift with an arrow, with the focus anywhere", async () => {
    sidebar();
    await screen.findByText("Launch ideas");
    const field = screen.getByRole("textbox", { name: "Message" });
    field.focus();
    expect(fireEvent.keyDown(field, { key: "ArrowRight", altKey: true, shiftKey: true })).toBe(
      false,
    );
    expect(currentSpace()).toBe("code");
    expect(fireEvent.keyDown(window, { key: "ArrowLeft", altKey: true, shiftKey: true })).toBe(
      false,
    );
    expect(currentSpace()).toBe("chat");
  });

  it("leaves every other chord alone, and the page keeps its default", async () => {
    sidebar();
    await screen.findByText("Launch ideas");
    for (const other of [
      // The Mac's chord, Super in the chord, a Ctrl held (AltGr, the drivers'
      // rotation, the words a field selects), and a lone modifier.
      { metaKey: true, altKey: true },
      { metaKey: true, altKey: true, shiftKey: true },
      { ctrlKey: true, altKey: true },
      { ctrlKey: true, altKey: true, shiftKey: true },
      { ctrlKey: true, shiftKey: true },
      { altKey: true },
      { shiftKey: true },
    ]) {
      expect(fireEvent.keyDown(window, { key: "ArrowRight", ...other })).toBe(true);
      expect(currentSpace()).toBe("chat");
    }
  });

  it("names the chord it reads, in each tooltip and in the sheet", async () => {
    render(
      <>
        <SpaceSwitch />
        <ShortcutsSheetHost />
      </>,
    );
    expect(screen.getByRole("button", { name: /Code/ }).title).toContain("Alt Shift →");
    expect(screen.getByRole("button", { name: /Chat/ }).title).toContain("Alt Shift ←");
    fireEvent.keyDown(window, { key: "?" });
    const sheet = screen.getByRole("dialog", { name: "Keyboard shortcuts" });
    const caps = (label: string) => {
      const row = within(sheet).getByText(label).closest("div");
      return within(row as HTMLElement)
        .getAllByText(/./, { selector: "kbd" })
        .map((cap) => cap.textContent);
    };
    expect(caps("Chat space")).toEqual(["Alt", "Shift", "←"]);
    expect(caps("Code space")).toEqual(["Alt", "Shift", "→"]);
  });
});

describe("the motion", () => {
  async function pointerSwitch() {
    sidebar();
    await screen.findByText("Launch ideas");
    fireEvent.click(screen.getByTitle(/^Code space/));
  }

  it("slides out then in on a pointer change", async () => {
    reduce(false);
    vi.useFakeTimers({ shouldAdvanceTime: true });
    await pointerSwitch();
    const stage = document.querySelector(".space-stage") as HTMLElement;
    await waitFor(() => expect(stage.dataset.phase).toBe("out"));
    expect(stage.dataset.space).toBe("chat");
    await act(async () => {
      vi.advanceTimersByTime(130);
    });
    expect(stage.dataset.space).toBe("code");
    expect(stage.dataset.phase).toBe("in");
  });

  it("changes at once under reduced motion", async () => {
    reduce(true);
    await pointerSwitch();
    const stage = document.querySelector(".space-stage") as HTMLElement;
    await waitFor(() => expect(stage.dataset.space).toBe("code"));
    expect(stage.dataset.phase).toBe("rest");
  });

  it("changes at once by keyboard, even with motion allowed", async () => {
    reduce(false);
    sidebar();
    await screen.findByText("Launch ideas");
    fireEvent.keyDown(window, { key: "ArrowRight", metaKey: true, altKey: true });
    const stage = document.querySelector(".space-stage") as HTMLElement;
    await waitFor(() => expect(stage.dataset.space).toBe("code"));
    expect(stage.dataset.phase).toBe("rest");
  });
});
