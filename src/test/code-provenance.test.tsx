// The run's provenance line (lot C8.2, ADR-0131): verified or not, the
// receipts absent, why not in its title, read again on a click and never on
// a timer, nothing for a run without a journal.

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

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
});
