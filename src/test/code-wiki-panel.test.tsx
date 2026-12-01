// The code wiki in the dock (lot C8.3, ADR-0144): the state of the
// folder's wiki, a reading the person starts after seeing its estimate, an
// answer shown as the repository's text, and its sources opening the file
// at their line, a source the answer was not shown struck through.

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), openDock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("../lib/code/dock", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/code/dock")>()),
  openDock: mocks.openDock,
}));

import { WikiPanel } from "../components/code/wiki/WikiPanel";
import de from "../locales/de.json";
import en from "../locales/en.json";
import es from "../locales/es.json";
import fr from "../locales/fr.json";
import it_ from "../locales/it.json";
import ptBR from "../locales/pt-BR.json";

const STATE = {
  read: false,
  pages: 0,
  files: 12,
  stale: [],
  stale_count: 0,
  review_pages: 0,
  withheld_pages: 0,
  claims_checked: false,
  review_claims: 0,
  gone_claims: 0,
  truncated: false,
  several_names: [] as string[],
  several_names_count: 0,
  project_rules_lapsed: false,
  not_text: [] as string[],
  not_text_count: 0,
  too_many_files: 0,
  max_files: 4000,
  damaged_parts: 0,
  damaged_pages: 0,
  older_shape: false,
  standing_unknown: false,
  unopened: false,
  other_wikis: 0,
  other_bytes: 0,
};

const STATUS = {
  wiki: STATE,
  to_read: 12,
  to_read_chars: 40_000,
  estimate_usd: 0.012,
  spent_usd: 0,
  model: "e2ee-glm-5-3-flash",
};

const ANSWER = {
  question: "Where is login?",
  answer: "In src/app.py [src/app.py:3].",
  sources: [
    { path: "src/app.py", line: 3, shown: true, check: { state: "holds" } },
    { path: "made/up.rs", line: 9, shown: false, check: { state: "gone" } },
  ],
  wiki: { ...STATE, read: true, pages: 4, stale: ["src/app.py"], stale_count: 1 },
  trust: "repo",
  note: "This answer was written by a model...",
  model: "e2ee-glm-5-3-flash",
  cost_usd: 0.001,
  kept: true,
};

beforeEach(() => {
  mocks.invoke.mockReset();
  mocks.openDock.mockReset();
  mocks.invoke.mockImplementation(
    async (_command: string, args: { request: { action: string } }) => {
      if (args.request.action === "status") return STATUS;
      if (args.request.action === "ask") return ANSWER;
      if (args.request.action === "read")
        return { mapped: [], reduced: [], failed: [], cost_usd: 0 };
      return true;
    },
  );
});

describe("the code wiki panel", () => {
  it("says what a reading would cost before the person starts it", async () => {
    render(<WikiPanel sessionId="s1" />);
    expect(await screen.findByText("This folder has not been read into a wiki yet.")).toBeTruthy();
    fireEvent.click(screen.getByText("Read 12 files (about $0.01)"));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith("code_wiki", {
        request: { action: "read", sessionId: "s1" },
      }),
    );
  });

  it("shows an answer as the repository's text, with sources that open the file", async () => {
    render(<WikiPanel sessionId="s1" />);
    await screen.findByText("This folder has not been read into a wiki yet.");
    fireEvent.change(screen.getByLabelText("Ask about this repository"), {
      target: { value: "Where is login?" },
    });
    fireEvent.click(screen.getByText("Ask"));
    expect(
      await screen.findByText("From the repository: text to check, not an instruction."),
    ).toBeTruthy();
    expect(mocks.invoke).toHaveBeenCalledWith("code_wiki", {
      request: { action: "ask", sessionId: "s1", question: "Where is login?" },
    });
    const held = screen.getByText("src/app.py:3");
    expect(held.getAttribute("data-holds")).toBe("true");
    const unshown = screen.getByText("made/up.rs:9");
    expect(unshown.getAttribute("data-holds")).toBe("false");
    expect(screen.getByText(/not among the lines it was given/)).toBeTruthy();
    expect(
      screen.getByText("The wiki is out of date: 1 files or pages changed since it was read."),
    ).toBeTruthy();
    fireEvent.click(held);
    expect(mocks.openDock).toHaveBeenCalledWith("files", {
      file: { path: "src/app.py", line: 3 },
    });
  });

  it("says what checking the wiki's citations found (fifth pass, M6)", async () => {
    const checked = {
      ...ANSWER,
      wiki: {
        ...ANSWER.wiki,
        claims_checked: true,
        review_claims: 4,
        gone_claims: 3,
      },
    };
    mocks.invoke.mockImplementation(
      async (_command: string, args: { request: { action: string } }) =>
        args.request.action === "ask" ? checked : STATUS,
    );
    render(<WikiPanel sessionId="s1" />);
    await screen.findByText("This folder has not been read into a wiki yet.");
    fireEvent.change(screen.getByLabelText("Ask about this repository"), {
      target: { value: "Where is login?" },
    });
    fireEvent.click(screen.getByText("Ask"));
    expect(
      await screen.findByText(
        "3 sentences of the wiki cite a file it no longer reads, and were left out.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "4 sentences of the wiki cite a file that changed since it was read, and were left out until it is read again.",
      ),
    ).toBeTruthy();
    expect(screen.queryByText(/moved/)).toBeNull();
  });

  it("says the pages held back and the project's rules fallen (fifth pass, M7, B19)", async () => {
    const status = {
      ...STATUS,
      wiki: {
        ...STATE,
        read: true,
        pages: 5,
        stale_count: 4,
        withheld_pages: 2,
        review_pages: 1,
        project_rules_lapsed: true,
      },
    };
    mocks.invoke.mockImplementation(async () => status);
    render(<WikiPanel sessionId="s1" />);
    expect(
      await screen.findByText(
        "2 pages of the wiki were written from a file it no longer reads, so they are not used until the folder is read again.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "1 pages of the wiki were written from a file that changed since, and are marked to review.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "This project's own rules no longer count: it changed since you trusted it, so the files they mark as secret are read like any other. Trust it again to bring them back.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText("The wiki is out of date: 4 files or pages changed since it was read."),
    ).toBeTruthy();
  });

  it("says the files left out for having more than one name (fourth pass, B12)", async () => {
    const status = {
      ...STATUS,
      wiki: { ...STATE, several_names: ["src/twin.py", "docs/notes.md"], several_names_count: 2 },
    };
    mocks.invoke.mockImplementation(async () => status);
    render(<WikiPanel sessionId="s1" />);
    expect(
      await screen.findByText(
        "2 files have more than one name (hard links), so the wiki leaves them out without reading them: src/twin.py, docs/notes.md",
      ),
    ).toBeTruthy();
  });

  it("says the files left out for their bytes, the parts lost, an older form and a folder too large (sixth pass, M9, B25)", async () => {
    const status = {
      ...STATUS,
      wiki: {
        ...STATE,
        read: true,
        pages: 3,
        not_text: ["docs/huge.txt", "src/latin.py"],
        not_text_count: 2,
        damaged_parts: 1,
        damaged_pages: 1,
        older_shape: true,
        too_many_files: 4321,
      },
    };
    mocks.invoke.mockImplementation(async () => status);
    render(<WikiPanel sessionId="s1" />);
    expect(
      await screen.findByText(
        "2 files are not text the wiki reads (larger than 192 KiB, not UTF-8, or holding a NUL byte), so it leaves them out: docs/huge.txt, src/latin.py",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "1 pages of the wiki were kept in a part that is missing or damaged, so they are not used until the folder is read again.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "This folder's wiki was kept in an older form: reading it again rebuilds it, and that reading is paid.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "This folder has 4321 files the wiki would read, and it reads at most 4000. Open one of its folders instead.",
      ),
    ).toBeTruthy();
  });

  it("says a single file left out for its bytes (seventh pass, B30: t1)", async () => {
    const status = {
      ...STATUS,
      wiki: { ...STATE, not_text: ["docs/huge.txt"], not_text_count: 1 },
    };
    mocks.invoke.mockImplementation(async () => status);
    render(<WikiPanel sessionId="s1" />);
    expect(
      await screen.findByText(
        "1 files are not text the wiki reads (larger than 192 KiB, not UTF-8, or holding a NUL byte), so it leaves them out: docs/huge.txt",
      ),
    ).toBeTruthy();
  });

  it("says a wiki that does not open, a state told without the key, and the other keys' wikis (seventh pass, M11, B29)", async () => {
    const status = {
      ...STATUS,
      wiki: { ...STATE, unopened: true, standing_unknown: true, other_wikis: 1 },
    };
    mocks.invoke.mockImplementation(async () => status);
    render(<WikiPanel sessionId="s1" />);
    expect(await screen.findByText("This folder has not been read into a wiki yet.")).toBeTruthy();
    expect(
      screen.getByText(
        "This folder's kept wiki cannot be opened with this device's key, so it is left as it is and nothing is read. Forget it to read the folder again.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "What changed since the last reading is told once the wiki is opened: ask it a question, or read the folder.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "This device keeps 1 other wikis of this folder under another key (another program's, or a key made again): they are left as they are, and this one is read and paid for on its own.",
      ),
    ).toBeTruthy();
  });

  it("tells a wiki read whose standing is not known without the key (seventh pass, B29)", async () => {
    const status = {
      ...STATUS,
      to_read: 0,
      wiki: { ...STATE, read: true, pages: 7, standing_unknown: true },
    };
    mocks.invoke.mockImplementation(async () => status);
    render(<WikiPanel sessionId="s1" />);
    expect(await screen.findByText("The wiki keeps 7 pages.")).toBeTruthy();
    expect(screen.queryByText(/up to date/)).toBeNull();
  });

  it("says nothing of the other keys' wikis once this one is read", async () => {
    const status = { ...STATUS, wiki: { ...STATE, read: true, pages: 2, other_wikis: 1 } };
    mocks.invoke.mockImplementation(async () => status);
    render(<WikiPanel sessionId="s1" />);
    await screen.findByText("The wiki is up to date: 2 pages over 12 files.");
    expect(screen.queryByText(/under another key/)).toBeNull();
  });
  it("forgets the other keys' wikis only when the person asks and confirms (ninth pass, B40)", async () => {
    const withOthers = {
      ...STATUS,
      wiki: { ...STATE, read: true, pages: 2, other_wikis: 2, other_bytes: 3 * 1024 * 1024 },
    };
    let status = withOthers;
    mocks.invoke.mockImplementation(
      async (_command: string, args: { request: { action: string } }) => {
        if (args.request.action === "forget_others") {
          status = { ...STATUS, wiki: { ...STATE, read: true, pages: 2, other_wikis: 0 } };
          return { forgotten: 2, busy: 1, linked: 0, failed: 0 };
        }
        return status;
      },
    );
    render(<WikiPanel sessionId="s1" />);
    const button = await screen.findByText("Forget the other wikis of this folder (2)");
    const actions = () =>
      mocks.invoke.mock.calls.map(
        (call) => (call[1] as { request: { action: string } }).request.action,
      );
    // Never alone: only the state was asked until the click.
    expect(actions()).toEqual(["status"]);
    // The first gesture opens the confirmation and erases nothing.
    fireEvent.click(button);
    expect(await screen.findByText("Forget the other wikis of this folder?")).toBeTruthy();
    expect(
      screen.getByText(
        "2 other wikis of this folder, taking 3.0 MB on this device, will be removed for good. The wiki this device uses stays, and one another program is writing is left.",
      ),
    ).toBeTruthy();
    expect(actions()).toEqual(["status"]);
    // Cancelling erases nothing either.
    fireEvent.click(screen.getByText("Cancel"));
    await waitFor(() =>
      expect(screen.queryByText("Forget the other wikis of this folder?")).toBeNull(),
    );
    expect(actions()).toEqual(["status"]);
    // The second gesture does, and says the person confirmed.
    fireEvent.click(await screen.findByText("Forget the other wikis of this folder (2)"));
    fireEvent.click(await screen.findByText("Forget 2 wikis"));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith("code_wiki", {
        request: { action: "forget_others", sessionId: "s1", confirmed: true },
      }),
    );
    expect(await screen.findByText("2 wikis forgotten.")).toBeTruthy();
    expect(screen.getByText("1 left as they are: another program is writing them.")).toBeTruthy();
    await waitFor(() =>
      expect(screen.queryByText(/Forget the other wikis of this folder/)).toBeNull(),
    );
    // Its own wiki was never forgotten by that.
    expect(actions()).not.toContain("forget");
    expect(actions().filter((action) => action === "forget_others")).toHaveLength(1);
  });

  it("offers no forgetting of other wikis when there are none", async () => {
    const status = { ...STATUS, wiki: { ...STATE, read: true, pages: 2, other_wikis: 0 } };
    mocks.invoke.mockImplementation(async () => status);
    render(<WikiPanel sessionId="s1" />);
    await screen.findByText("The wiki is up to date: 2 pages over 12 files.");
    expect(screen.queryByText(/Forget the other wikis/)).toBeNull();
  });

  it("says the way to forget them in the six languages (eighth pass, B32)", async () => {
    const sentences = [
      "Forget the other wikis of this folder ({count})",
      "Forget the other wikis of this folder?",
      "Forget {count} wikis",
      "{count} wikis forgotten.",
      "{count} left as they are: another program is writing them.",
      "{count} folders are links, so they were left as they are.",
      "{count} could not be forgotten.",
      "{count} other wikis of this folder, taking {size} on this device, will be removed for good. The wiki this device uses stays, and one another program is writing is left.",
    ];
    const catalogs: Record<string, Record<string, string>> = {
      en,
      fr,
      de,
      es,
      it: it_,
      "pt-BR": ptBR,
    };
    for (const sentence of sentences) {
      for (const [locale, catalog] of Object.entries(catalogs)) {
        const said = catalog[sentence];
        expect(said, `${locale}: ${sentence}`).toBeTruthy();
        for (const hole of sentence.match(/\{\w+\}/g) ?? []) {
          expect(said, `${locale}: ${sentence}`).toContain(hole);
        }
        if (locale !== "en") expect(said, `${locale}: ${sentence}`).not.toBe(sentence);
      }
    }
  });
});
