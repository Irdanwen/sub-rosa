// The run's provenance line (lot C8.2, ADR-0131): verified or not, the
// receipts absent, why not in its title, read again on a click and never on
// a timer, nothing for a run without a journal.

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, handler: (event: { payload: unknown }) => void) => {
    mocks.listeners.set(name, handler);
    return () => mocks.listeners.delete(name);
  }),
}));

import { RunProvenance } from "../components/code/RunProvenance";
import type { RunProvenance as Provenance } from "../lib/code/provenance";

const VERIFIED: Provenance = {
  runId: "run_1",
  state: "verified",
  code: null,
  lines: 12,
  checkpoints: 2,
  completions: 3,
  receiptsAbsent: true,
  commit: "c0ffee",
};

beforeEach(() => {
  mocks.invoke.mockReset();
  mocks.listeners.clear();
});

describe("the run's provenance line", () => {
  it("says verified, and that the receipts are absent", async () => {
    mocks.invoke.mockResolvedValueOnce(VERIFIED);
    render(<RunProvenance sessionId="s1" />);
    const line = await screen.findByText("Provenance: verified");
    expect(screen.getByText("· receipts absent")).toBeTruthy();
    const button = line.closest("button");
    expect(button?.getAttribute("data-provenance")).toBe("verified");
    expect(button?.getAttribute("title")).toContain("not what ran on this device");
    expect(mocks.invoke).toHaveBeenCalledWith("code_run_provenance", {
      request: { sessionId: "s1" },
    });
  });

  it("says not verified, and why, and reads again only on a click", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    mocks.invoke.mockResolvedValue({ ...VERIFIED, state: "unverified", code: "undeclared_change" });
    render(<RunProvenance sessionId="s1" />);
    const line = await screen.findByText("Provenance: not verified");
    expect(line.closest("button")?.getAttribute("title")).toContain(
      "The commit holds a change the journal does not declare.",
    );
    vi.advanceTimersByTime(60_000);
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
    fireEvent.click(line);
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledTimes(2));
    vi.useRealTimers();
  });

  it("shows nothing for a run without a journal, or when it cannot be read", async () => {
    mocks.invoke.mockResolvedValueOnce({ ...VERIFIED, state: "none" });
    const { container, unmount } = render(<RunProvenance sessionId="s1" />);
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalled());
    expect(container.textContent).toBe("");
    unmount();
    mocks.invoke.mockRejectedValueOnce(new Error("no"));
    const second = render(<RunProvenance sessionId="s2" />);
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledTimes(2));
    expect(second.container.textContent).toBe("");
  });

  it("never says a bare verified for a run outside the jail, and says a partial journal", async () => {
    mocks.invoke.mockResolvedValueOnce({
      ...VERIFIED,
      state: "verified_outside_jail",
      completions: 0,
      partial: ["app_run"],
      models: ["kimi-k2-7-code"],
      mode: "build",
      engine: "hermes",
    });
    render(<RunProvenance sessionId="s1" />);
    const line = await screen.findByText("Provenance: verified outside the jail");
    const button = line.closest("button");
    expect(button?.getAttribute("data-provenance")).toBe("verified_outside_jail");
    expect(screen.queryByText("Provenance: verified")).toBeNull();
    expect(screen.getByText("· partial journal")).toBeTruthy();
    // No completion journaled: no receipt to call absent.
    expect(screen.queryByText("· receipts absent")).toBeNull();
    const title = button?.getAttribute("title") ?? "";
    expect(title).toContain("does not hold");
    expect(title).toContain("Model: kimi-k2-7-code. Mode: build. Engine: hermes.");
    expect(title).toContain("Partial journal");
  });

  it("says why a journal that lost lines is not verified, without claiming they were lost", async () => {
    mocks.invoke.mockResolvedValueOnce({ ...VERIFIED, state: "unverified", code: "incomplete" });
    render(<RunProvenance sessionId="s1" />);
    const line = await screen.findByText("Provenance: not verified");
    const title = line.closest("button")?.getAttribute("title") ?? "";
    expect(title).toContain("it is incomplete");
    expect(title).toContain("stopped without settling");
    expect(title).not.toContain("This device lost lines");
  });

  it("says a data folder that takes no lock, never a journal not signed yet", async () => {
    mocks.invoke.mockResolvedValueOnce({ ...VERIFIED, state: "unverified", code: "no_locks" });
    render(<RunProvenance sessionId="s1" />);
    const line = await screen.findByText("Provenance: not verified");
    const title = line.closest("button")?.getAttribute("title") ?? "";
    expect(title).toContain("does not take file locks");
    expect(title).not.toContain("Not signed yet");
  });

  it("says a commit's note while it is written and why a commit has none, read again on Rust's word", async () => {
    mocks.invoke.mockResolvedValueOnce({
      ...VERIFIED,
      note: { commit: "c0ffee", state: "writing", code: null },
    });
    render(<RunProvenance sessionId="s1" />);
    expect(await screen.findByText("· writing the commit's note")).toBeTruthy();
    await waitFor(() => expect(mocks.listeners.has("subrosa://code-provenance")).toBe(true));
    mocks.invoke.mockResolvedValueOnce({
      ...VERIFIED,
      state: "unverified",
      code: "unsigned",
      note: { commit: "c0ffee", state: "refused", code: "code_provenance_followed" },
    });
    // Another chat's word reads nothing; this chat's reads again.
    mocks.listeners.get("subrosa://code-provenance")?.({ payload: { sessionId: "s2" } });
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
    mocks.listeners.get("subrosa://code-provenance")?.({ payload: { sessionId: "s1" } });
    const refused = await screen.findByText("· commit without a note");
    const title = refused.closest("button")?.getAttribute("title") ?? "";
    expect(title).toContain("Commit c0ffee has no provenance note");
    expect(title).toContain("a run of the code CLI still follows this run");
    expect(title).toContain("subrosa-code provenance attach run_1 c0ffee");
    expect(screen.queryByText("· writing the commit's note")).toBeNull();
  });

  it("says a commit's note that could not be written for another reason", async () => {
    mocks.invoke.mockResolvedValueOnce({
      ...VERIFIED,
      note: { commit: "beef", state: "refused", code: "code_provenance_key_unavailable" },
    });
    render(<RunProvenance sessionId="s1" />);
    const refused = await screen.findByText("· commit without a note");
    expect(refused.closest("button")?.getAttribute("title")).toContain(
      "Commit beef has no provenance note: it could not be written.",
    );
  });
});
